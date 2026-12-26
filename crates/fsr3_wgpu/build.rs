use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

const FFX_SDK_TAG: &str = "v1.1.4";
const FFX_SDK_REPO: &str = "https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK.git";
const VULKAN_HEADERS_TAG: &str = "v1.3.296";
const VULKAN_HEADERS_REPO: &str = "https://github.com/KhronosGroup/Vulkan-Headers.git";

fn main() {
    println!("cargo:rerun-if-env-changed=FFX_SDK_DIR");
    println!("cargo:rerun-if-env-changed=VULKAN_SDK");
    println!("cargo:rerun-if-env-changed=GLSLANG_VALIDATOR");
    println!("cargo:rerun-if-changed=native/ffx_posix_compat.h");
    println!("cargo:rerun-if-changed=native/ffx_sc_tool.cpp");
    println!("cargo:rerun-if-changed=native/ffx_api_vk_upscale.cpp");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));

    let sdk_root = locate_or_fetch_ffx_sdk(&out_dir);
    let vk_include = locate_or_fetch_vulkan_headers(&out_dir);
    let glslang = locate_glslang_validator(&sdk_root);

    let generated_shaders_dir = out_dir.join("ffx_shaders");
    let sentinel =
        generated_shaders_dir.join("ffx_fsr3upscaler_rcas_pass_wave64_16bit_permutations.h");
    if !sentinel.exists() {
        let sc_tool = build_shader_compiler_tool(&manifest_dir, &sdk_root, &out_dir);
        let temp_dir = out_dir.join("ffx_shaders_tmp");
        let status = Command::new(&sc_tool)
            .arg(&glslang)
            .arg(&sdk_root)
            .arg(&generated_shaders_dir)
            .arg(&temp_dir)
            .status()
            .expect("failed to execute ffx_sc_tool");
        assert!(
            status.success(),
            "ffx_sc_tool failed compiling FSR 3.1 Vulkan SPIR-V shaders (exit {status})"
        );
    }

    build_ffx_static_lib(
        &manifest_dir,
        &sdk_root,
        &vk_include,
        &generated_shaders_dir,
    );
}

fn locate_or_fetch_ffx_sdk(out_dir: &Path) -> PathBuf {
    if let Ok(dir) = env::var("FFX_SDK_DIR") {
        let path = PathBuf::from(&dir);
        assert!(
            path.join("sdk/src/components/fsr3upscaler/ffx_fsr3upscaler.cpp")
                .exists(),
            "FFX_SDK_DIR={dir} does not contain FidelityFX SDK v1.1 sources"
        );
        return path;
    }

    let cached = out_dir.join(format!("ffx-sdk-{FFX_SDK_TAG}"));
    if cached
        .join("sdk/src/components/fsr3upscaler/ffx_fsr3upscaler.cpp")
        .exists()
    {
        return cached;
    }

    let status = Command::new("git")
        .args([
            "clone",
            "--depth",
            "1",
            "--branch",
            FFX_SDK_TAG,
            FFX_SDK_REPO,
        ])
        .arg(&cached)
        .status()
        .expect("failed to invoke `git` to fetch FidelityFX SDK (or set FFX_SDK_DIR)");
    assert!(
        status.success(),
        "failed to clone FidelityFX SDK {FFX_SDK_TAG}; set FFX_SDK_DIR to a local checkout"
    );
    cached
}

fn locate_or_fetch_vulkan_headers(out_dir: &Path) -> PathBuf {
    if let Ok(vk_sdk) = env::var("VULKAN_SDK") {
        let inc = PathBuf::from(vk_sdk).join("include");
        if inc.join("vulkan/vulkan.h").exists() {
            return inc;
        }
    }
    for candidate in ["/usr/include", "/usr/local/include"] {
        let inc = PathBuf::from(candidate);
        if inc.join("vulkan/vulkan.h").exists() {
            return inc;
        }
    }

    let cached = out_dir.join(format!("vulkan-headers-{VULKAN_HEADERS_TAG}"));
    let inc = cached.join("include");
    if inc.join("vulkan/vulkan.h").exists() {
        return inc;
    }

    let status = Command::new("git")
        .args([
            "clone",
            "--depth",
            "1",
            "--branch",
            VULKAN_HEADERS_TAG,
            VULKAN_HEADERS_REPO,
        ])
        .arg(&cached)
        .status()
        .expect("failed to invoke `git` to fetch Khronos Vulkan-Headers");
    assert!(
        status.success(),
        "failed to clone Vulkan-Headers {VULKAN_HEADERS_TAG}; install vulkan-headers or set VULKAN_SDK"
    );
    inc
}

fn locate_glslang_validator(sdk_root: &Path) -> PathBuf {
    if let Ok(exe) = env::var("GLSLANG_VALIDATOR") {
        return PathBuf::from(exe);
    }
    if cfg!(windows) {
        let bundled = sdk_root.join("sdk/tools/binary_store/glslangValidator.exe");
        if bundled.exists() {
            return bundled;
        }
    }
    PathBuf::from("glslangValidator")
}

fn build_shader_compiler_tool(manifest_dir: &Path, sdk_root: &Path, out_dir: &Path) -> PathBuf {
    let tool_exe = out_dir.join(if cfg!(windows) {
        "ffx_sc_tool.exe"
    } else {
        "ffx_sc_tool"
    });
    let spv_reflect_dir = sdk_root.join("sdk/tools/ffx_shader_compiler/libs/SPIRV-Reflect");
    let spv_reflect_c = spv_reflect_dir.join("spirv_reflect.c");
    let tool_cpp = manifest_dir.join("native/ffx_sc_tool.cpp");

    // Compile spirv_reflect.c as C object, then link with C++17 ffx_sc_tool.cpp.
    let spv_obj = out_dir.join("spirv_reflect.o");
    let cc_cmd = env::var("HOST_CC").unwrap_or_else(|_| "cc".to_string());
    let cxx_cmd = env::var("HOST_CXX").unwrap_or_else(|_| "c++".to_string());

    let c_status = Command::new(&cc_cmd)
        .args(["-O2", "-c"])
        .arg("-I")
        .arg(&spv_reflect_dir)
        .arg(&spv_reflect_c)
        .arg("-o")
        .arg(&spv_obj)
        .status()
        .expect("failed to compile spirv_reflect.c with host C compiler");
    assert!(c_status.success(), "spirv_reflect.c compilation failed");

    let cxx_status = Command::new(&cxx_cmd)
        .args(["-O2", "-std=c++17"])
        .arg("-I")
        .arg(&spv_reflect_dir)
        .arg(&tool_cpp)
        .arg(&spv_obj)
        .arg("-o")
        .arg(&tool_exe)
        .args(if cfg!(unix) {
            &["-lpthread"][..]
        } else {
            &[][..]
        })
        .status()
        .expect("failed to compile ffx_sc_tool.cpp with host C++ compiler");
    assert!(cxx_status.success(), "ffx_sc_tool.cpp compilation failed");

    tool_exe
}

fn build_ffx_static_lib(
    manifest_dir: &Path,
    sdk_root: &Path,
    vk_include: &Path,
    generated_shaders_dir: &Path,
) {
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let override_inc = out_dir.join("ffx_override");
    if !cfg!(target_os = "windows") {
        // On non-Windows platforms `sizeof(wchar_t) == 4` (vs 2 on Windows), which makes
        // `FfxFsr3UpscalerContext_Private` (~838 KB) exceed AMD's default 512 KB buffer.
        // Using `#include_next` keeps `FFX_SDK_DIR` completely read-only and unmodified.
        let host_dir = override_inc.join("FidelityFX/host");
        std::fs::create_dir_all(&host_dir).expect("failed to create ffx_override dir");
        std::fs::write(
            host_dir.join("ffx_types.h"),
            "#pragma once\n\
             #include_next <FidelityFX/host/ffx_types.h>\n\
             #undef FFX_SDK_DEFAULT_CONTEXT_SIZE\n\
             #define FFX_SDK_DEFAULT_CONTEXT_SIZE (1024 * 256)\n",
        )
        .expect("failed to write ffx_types.h override");
    }

    let mut build = cc::Build::new();
    build
        .cpp(true)
        .std("c++17")
        .warnings(false)
        .define("FFX_BACKEND_VK", None)
        .define("FFX_FSR3UPSCALER", None)
        .define("FFX_GCC", "1")
        .include(vk_include);
    if !cfg!(target_os = "windows") {
        build.include(&override_inc);
    }
    build
        .include(sdk_root.join("sdk/include"))
        .include(sdk_root.join("ffx-api/include"))
        .include(sdk_root.join("sdk/src/shared"))
        .include(sdk_root.join("sdk/src/components"))
        .include(sdk_root.join("sdk/src/backends/shared"))
        .include(generated_shaders_dir);

    let compat_h = manifest_dir.join("native/ffx_posix_compat.h");
    if !cfg!(target_env = "msvc") {
        build.flag("-include").flag(compat_h.to_str().unwrap());
        build.flag("-Wno-deprecated-declarations");
        build.flag("-Wno-missing-field-initializers");
        build.flag("-Wno-unused-parameter");
        build.flag("-Wno-sign-compare");
    }

    // Upstream FidelityFX SDK v1.1.4 declares `EffectContext` as `alignas(32)` in `ffx_vk.cpp`,
    // yet `CreateBackendContextVK` carves `pEffectContexts` out of `scratchBuffer` using 4-byte
    // `FFX_ALIGN_UP(..., sizeof(uint32_t))` offsets. Under `-O3` release builds this causes GCC/Clang
    // to emit 16-byte aligned `movaps` stores onto 8-byte aligned addresses (SIGSEGV). Strip the
    // violated `alignas(32)` into a patched copy under `OUT_DIR` while keeping `FFX_SDK_DIR` clean.
    let ffx_vk_src = std::fs::read_to_string(sdk_root.join("sdk/src/backends/vk/ffx_vk.cpp"))
        .expect("failed to read ffx_vk.cpp");
    let ffx_vk_patched_src = ffx_vk_src.replace(
        "typedef struct alignas(32) EffectContext",
        "typedef struct EffectContext",
    );
    let ffx_vk_patched_path = out_dir.join("ffx_vk_patched.cpp");
    std::fs::write(&ffx_vk_patched_path, ffx_vk_patched_src)
        .expect("failed to write patched ffx_vk_patched.cpp");

    build
        .file(sdk_root.join("sdk/src/shared/ffx_assert.cpp"))
        .file(sdk_root.join("sdk/src/shared/ffx_object_management.cpp"))
        .file(sdk_root.join("sdk/src/shared/ffx_breadcrumbs_list.cpp"))
        .file(sdk_root.join("sdk/src/components/fsr3upscaler/ffx_fsr3upscaler.cpp"))
        .file(sdk_root.join("sdk/src/backends/shared/ffx_shader_blobs.cpp"))
        .file(
            sdk_root
                .join("sdk/src/backends/shared/blob_accessors/ffx_fsr3upscaler_shaderblobs.cpp"),
        )
        .file(&ffx_vk_patched_path)
        .file(manifest_dir.join("native/ffx_api_vk_upscale.cpp"));

    build.compile("ffx_fsr3_vk");

    if cfg!(target_os = "windows") {
        println!("cargo:rustc-link-lib=vulkan-1");
    } else {
        println!("cargo:rustc-link-lib=vulkan");
    }
}
