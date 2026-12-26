// Portable host shader permutation compiler for AMD FidelityFX FSR 3.1 Vulkan GLSL shaders.
// Invokes glslangValidator + AMD's vendored SPIRV-Reflect to emit the exact *_permutations.h
// headers consumed by sdk/src/backends/shared/blob_accessors/ffx_fsr3upscaler_shaderblobs.cpp.

#include <algorithm>
#include <array>
#include <atomic>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <map>
#include <mutex>
#include <sstream>
#include <string>
#include <thread>
#include <unordered_map>
#include <unordered_set>
#include <vector>

#include <spirv_reflect.h>

namespace fs = std::filesystem;

struct ResourceInfo
{
    std::string name;
    uint32_t    binding;
    uint32_t    count;
    uint32_t    set;
};

struct ReflectionData
{
    std::vector<ResourceInfo> constantBuffers;
    std::vector<ResourceInfo> srvTextures;
    std::vector<ResourceInfo> uavTextures;
    std::vector<ResourceInfo> srvBuffers;
    std::vector<ResourceInfo> uavBuffers;
    std::vector<ResourceInfo> samplers;
    std::vector<ResourceInfo> rtAccelerationStructures;
};

struct CompiledVariant
{
    std::string          hashHex;
    std::vector<uint8_t> spirv;
    ReflectionData       reflection;
};

static const std::array<const char*, 6> kPermOptions = {
    "FFX_FSR3UPSCALER_OPTION_REPROJECT_USE_LANCZOS_TYPE",
    "FFX_FSR3UPSCALER_OPTION_HDR_COLOR_INPUT",
    "FFX_FSR3UPSCALER_OPTION_LOW_RESOLUTION_MOTION_VECTORS",
    "FFX_FSR3UPSCALER_OPTION_JITTERED_MOTION_VECTORS",
    "FFX_FSR3UPSCALER_OPTION_INVERTED_DEPTH",
    "FFX_FSR3UPSCALER_OPTION_APPLY_SHARPENING",
};

static std::string fnv1a128_hex(const std::vector<uint8_t>& data)
{
    uint64_t h1 = 0xcbf29ce484222325ULL;
    uint64_t h2 = 0x84222325cbf29ce4ULL;
    for (size_t i = 0; i < data.size(); ++i)
    {
        h1 ^= data[i];
        h1 *= 0x100000001b3ULL;
        h2 ^= data[data.size() - 1 - i];
        h2 *= 0x100000001b3ULL;
    }
    char buf[33];
    std::snprintf(buf, sizeof(buf), "%016llx%016llx",
                  static_cast<unsigned long long>(h1),
                  static_cast<unsigned long long>(h2));
    return std::string(buf);
}

static bool findInclude(const std::string& inc, const std::vector<fs::path>& includeDirs, fs::path& outPath)
{
    if (fs::exists(inc))
    {
        outPath = fs::weakly_canonical(inc);
        return true;
    }
    for (const auto& dir : includeDirs)
    {
        fs::path candidate = dir / inc;
        if (fs::exists(candidate))
        {
            outPath = fs::weakly_canonical(candidate);
            return true;
        }
    }
    return false;
}

static uint32_t detectUsedOptionMask(const fs::path& shaderPath, const std::vector<fs::path>& includeDirs)
{
    uint32_t mask = 0;
    std::vector<fs::path> stack{shaderPath};
    std::unordered_set<std::string> visited;

    while (!stack.empty())
    {
        fs::path current = stack.back();
        stack.pop_back();
        std::string key = current.string();
        if (!visited.insert(key).second)
            continue;

        std::ifstream ifs(current);
        if (!ifs.is_open())
            continue;

        std::string line;
        while (std::getline(ifs, line))
        {
            for (uint32_t bit = 0; bit < kPermOptions.size(); ++bit)
            {
                if ((mask & (1u << bit)) == 0 && line.find(kPermOptions[bit]) != std::string::npos)
                {
                    mask |= (1u << bit);
                }
            }
            auto pos = line.find("#include");
            if (pos != std::string::npos)
            {
                auto q1 = line.find_first_of("\"<", pos + 8);
                if (q1 != std::string::npos)
                {
                    char closeChar = (line[q1] == '"') ? '"' : '>';
                    auto q2 = line.find(closeChar, q1 + 1);
                    if (q2 != std::string::npos)
                    {
                        std::string incName = line.substr(q1 + 1, q2 - q1 - 1);
                        fs::path incPath;
                        if (findInclude(incName, includeDirs, incPath))
                            stack.push_back(incPath);
                    }
                }
            }
        }
    }
    return mask;
}

static bool reflectSpirv(const std::vector<uint8_t>& spirv, ReflectionData& out)
{
    SpvReflectShaderModule mod;
    if (spvReflectCreateShaderModule(spirv.size(), spirv.data(), &mod) != SPV_REFLECT_RESULT_SUCCESS)
        return false;

    uint32_t setCount = 0;
    if (spvReflectEnumerateDescriptorSets(&mod, &setCount, nullptr) != SPV_REFLECT_RESULT_SUCCESS)
    {
        spvReflectDestroyShaderModule(&mod);
        return false;
    }
    std::vector<SpvReflectDescriptorSet*> sets(setCount);
    if (setCount > 0 && spvReflectEnumerateDescriptorSets(&mod, &setCount, sets.data()) != SPV_REFLECT_RESULT_SUCCESS)
    {
        spvReflectDestroyShaderModule(&mod);
        return false;
    }

    for (auto* ds : sets)
    {
        for (uint32_t bi = 0; bi < ds->binding_count; ++bi)
        {
            SpvReflectDescriptorBinding* b = ds->bindings[bi];
            ResourceInfo info{b->name ? b->name : "", b->binding, b->count, ds->set};
            switch (b->descriptor_type)
            {
            case SPV_REFLECT_DESCRIPTOR_TYPE_UNIFORM_BUFFER:
                out.constantBuffers.push_back(info);
                break;
            case SPV_REFLECT_DESCRIPTOR_TYPE_SAMPLED_IMAGE:
                out.srvTextures.push_back(info);
                break;
            case SPV_REFLECT_DESCRIPTOR_TYPE_SAMPLER:
                out.samplers.push_back(info);
                break;
            case SPV_REFLECT_DESCRIPTOR_TYPE_STORAGE_IMAGE:
                out.uavTextures.push_back(info);
                break;
            case SPV_REFLECT_DESCRIPTOR_TYPE_STORAGE_BUFFER:
                if (b->resource_type == SPV_REFLECT_RESOURCE_FLAG_SRV)
                    out.srvBuffers.push_back(info);
                else
                    out.uavBuffers.push_back(info);
                break;
            case SPV_REFLECT_DESCRIPTOR_TYPE_ACCELERATION_STRUCTURE_KHR:
                out.rtAccelerationStructures.push_back(info);
                break;
            default:
                spvReflectDestroyShaderModule(&mod);
                return false;
            }
        }
    }

    spvReflectDestroyShaderModule(&mod);
    return true;
}

static void writeResourceArrays(FILE* fp, const std::string& permName, const std::vector<ResourceInfo>& items, const char* kind)
{
    if (items.empty())
        return;
    std::fprintf(fp, "static const char* g_%s_%sResourceNames[] = {", permName.c_str(), kind);
    for (const auto& it : items)
        std::fprintf(fp, " \"%s\",", it.name.c_str());
    std::fprintf(fp, " };\n");

    std::fprintf(fp, "static const uint32_t g_%s_%sResourceBindings[] = {", permName.c_str(), kind);
    for (const auto& it : items)
        std::fprintf(fp, " %u,", it.binding);
    std::fprintf(fp, " };\n");

    std::fprintf(fp, "static const uint32_t g_%s_%sResourceCounts[] = {", permName.c_str(), kind);
    for (const auto& it : items)
        std::fprintf(fp, " %u,", it.count);
    std::fprintf(fp, " };\n");

    std::fprintf(fp, "static const uint32_t g_%s_%sResourceSets[] = {", permName.c_str(), kind);
    for (const auto& it : items)
        std::fprintf(fp, " %u,", it.set);
    std::fprintf(fp, " };\n\n");
}

static void writeResourceEntry(FILE* fp, const std::string& permName, size_t count, const char* kind)
{
    if (count == 0)
    {
        std::fprintf(fp, "0, 0, 0, 0, 0, ");
    }
    else
    {
        std::fprintf(fp, "%zu, g_%s_%sResourceNames, g_%s_%sResourceBindings, g_%s_%sResourceCounts, g_%s_%sResourceSets, ",
                     count,
                     permName.c_str(), kind,
                     permName.c_str(), kind,
                     permName.c_str(), kind,
                     permName.c_str(), kind);
    }
}

static bool writeBinaryHeader(const fs::path& outDir, const std::string& variantPrefix, const CompiledVariant& v)
{
    std::string permName = variantPrefix + "_" + v.hashHex;
    fs::path outPath = outDir / (permName + ".h");
    FILE* fp = std::fopen(outPath.string().c_str(), "wb");
    if (!fp)
        return false;

    std::fprintf(fp, "#pragma once\n#include <stdint.h>\n\n");
    writeResourceArrays(fp, permName, v.reflection.constantBuffers, "CBV");
    writeResourceArrays(fp, permName, v.reflection.srvTextures, "TextureSRV");
    writeResourceArrays(fp, permName, v.reflection.uavTextures, "TextureUAV");
    writeResourceArrays(fp, permName, v.reflection.srvBuffers, "BufferSRV");
    writeResourceArrays(fp, permName, v.reflection.uavBuffers, "BufferUAV");
    writeResourceArrays(fp, permName, v.reflection.samplers, "Sampler");
    writeResourceArrays(fp, permName, v.reflection.rtAccelerationStructures, "RTAccelerationStructure");

    std::fprintf(fp, "static const uint32_t g_%s_size = %zu;\n\n", permName.c_str(), v.spirv.size());
    std::fprintf(fp, "static const unsigned char g_%s_data[] = {\n", permName.c_str());
    for (size_t i = 0; i < v.spirv.size(); ++i)
    {
        std::fprintf(fp, "0x%02x%s", v.spirv[i],
                     (i + 1 == v.spirv.size()) ? "" : (((i + 1) % 16 == 0) ? ",\n" : ","));
    }
    std::fprintf(fp, "\n};\n");
    std::fclose(fp);
    return true;
}

static bool writePermutationsHeader(
    const fs::path& outDir,
    const std::string& headerShaderName,
    const std::string& dataPrefix,
    const std::vector<CompiledVariant>& uniques,
    const std::array<uint32_t, 64>& indirection)
{
    fs::path outPath = outDir / (headerShaderName + "_permutations.h");
    FILE* fp = std::fopen(outPath.string().c_str(), "wb");
    if (!fp)
        return false;

    std::fprintf(fp, "#pragma once\n#include <stdint.h>\n\n");
    for (const auto& u : uniques)
    {
        std::fprintf(fp, "#include \"%s_%s.h\"\n", dataPrefix.c_str(), u.hashHex.c_str());
    }
    std::fprintf(fp, "\n");

    std::fprintf(fp, "typedef union %s_PermutationKey {\n", headerShaderName.c_str());
    std::fprintf(fp, "    struct {\n");
    for (const char* opt : kPermOptions)
    {
        std::fprintf(fp, "        uint32_t %s : 1;\n", opt);
    }
    std::fprintf(fp, "    };\n");
    std::fprintf(fp, "    uint32_t index;\n");
    std::fprintf(fp, "} %s_PermutationKey;\n\n", headerShaderName.c_str());

    std::fprintf(fp, "typedef struct %s_PermutationInfo {\n", headerShaderName.c_str());
    std::fprintf(fp, "    const uint32_t       blobSize;\n");
    std::fprintf(fp, "    const unsigned char* blobData;\n\n");
    std::fprintf(fp, "    const uint32_t  numConstantBuffers;\n");
    std::fprintf(fp, "    const char**    constantBufferNames;\n");
    std::fprintf(fp, "    const uint32_t* constantBufferBindings;\n");
    std::fprintf(fp, "    const uint32_t* constantBufferCounts;\n");
    std::fprintf(fp, "    const uint32_t* constantBufferSpaces;\n\n");
    std::fprintf(fp, "    const uint32_t  numSRVTextures;\n");
    std::fprintf(fp, "    const char**    srvTextureNames;\n");
    std::fprintf(fp, "    const uint32_t* srvTextureBindings;\n");
    std::fprintf(fp, "    const uint32_t* srvTextureCounts;\n");
    std::fprintf(fp, "    const uint32_t* srvTextureSpaces;\n\n");
    std::fprintf(fp, "    const uint32_t  numUAVTextures;\n");
    std::fprintf(fp, "    const char**    uavTextureNames;\n");
    std::fprintf(fp, "    const uint32_t* uavTextureBindings;\n");
    std::fprintf(fp, "    const uint32_t* uavTextureCounts;\n");
    std::fprintf(fp, "    const uint32_t* uavTextureSpaces;\n\n");
    std::fprintf(fp, "    const uint32_t  numSRVBuffers;\n");
    std::fprintf(fp, "    const char**    srvBufferNames;\n");
    std::fprintf(fp, "    const uint32_t* srvBufferBindings;\n");
    std::fprintf(fp, "    const uint32_t* srvBufferCounts;\n");
    std::fprintf(fp, "    const uint32_t* srvBufferSpaces;\n\n");
    std::fprintf(fp, "    const uint32_t  numUAVBuffers;\n");
    std::fprintf(fp, "    const char**    uavBufferNames;\n");
    std::fprintf(fp, "    const uint32_t* uavBufferBindings;\n");
    std::fprintf(fp, "    const uint32_t* uavBufferCounts;\n");
    std::fprintf(fp, "    const uint32_t* uavBufferSpaces;\n\n");
    std::fprintf(fp, "    const uint32_t  numSamplers;\n");
    std::fprintf(fp, "    const char**    samplerNames;\n");
    std::fprintf(fp, "    const uint32_t* samplerBindings;\n");
    std::fprintf(fp, "    const uint32_t* samplerCounts;\n");
    std::fprintf(fp, "    const uint32_t* samplerSpaces;\n\n");
    std::fprintf(fp, "    const uint32_t  numRTAccelerationStructures;\n");
    std::fprintf(fp, "    const char**    rtAccelerationStructureNames;\n");
    std::fprintf(fp, "    const uint32_t* rtAccelerationStructureBindings;\n");
    std::fprintf(fp, "    const uint32_t* rtAccelerationStructureCounts;\n");
    std::fprintf(fp, "    const uint32_t* rtAccelerationStructureSpaces;\n");
    std::fprintf(fp, "} %s_PermutationInfo;\n\n", headerShaderName.c_str());

    std::fprintf(fp, "static const uint32_t g_%s_IndirectionTable[] = {\n", headerShaderName.c_str());
    for (uint32_t idx : indirection)
    {
        std::fprintf(fp, "    %u,\n", idx);
    }
    std::fprintf(fp, "};\n\n");

    std::fprintf(fp, "static const %s_PermutationInfo g_%s_PermutationInfo[] = {\n",
                 headerShaderName.c_str(), headerShaderName.c_str());
    for (const auto& u : uniques)
    {
        std::string permName = dataPrefix + "_" + u.hashHex;
        std::fprintf(fp, "    { g_%s_size, g_%s_data, ", permName.c_str(), permName.c_str());
        writeResourceEntry(fp, permName, u.reflection.constantBuffers.size(), "CBV");
        writeResourceEntry(fp, permName, u.reflection.srvTextures.size(), "TextureSRV");
        writeResourceEntry(fp, permName, u.reflection.uavTextures.size(), "TextureUAV");
        writeResourceEntry(fp, permName, u.reflection.srvBuffers.size(), "BufferSRV");
        writeResourceEntry(fp, permName, u.reflection.uavBuffers.size(), "BufferUAV");
        writeResourceEntry(fp, permName, u.reflection.samplers.size(), "Sampler");
        writeResourceEntry(fp, permName, u.reflection.rtAccelerationStructures.size(), "RTAccelerationStructure");
        std::fprintf(fp, "},\n");
    }
    std::fprintf(fp, "};\n");
    std::fclose(fp);
    return true;
}

static bool compilePassHalfMode(
    const std::string& glslangExe,
    const fs::path& shaderPath,
    const std::string& baseName,
    int halfMode,
    const std::vector<fs::path>& includeDirs,
    const fs::path& outDir,
    const fs::path& tempDir,
    uint32_t usedMask)
{
    std::string suffix = (halfMode == 1) ? "_16bit" : "";
    std::string wave32Name = baseName + suffix;
    std::string wave64Name = baseName + "_wave64" + suffix;

    // Collect only canonical keys (bits not in usedMask stay 0)
    std::vector<uint32_t> canonicalKeys;
    for (uint32_t k = 0; k < 64; ++k)
    {
        if ((k & ~usedMask) == 0)
            canonicalKeys.push_back(k);
    }

    struct JobResult
    {
        uint32_t             key;
        bool                 ok = false;
        std::vector<uint8_t> spirv;
        ReflectionData       reflection;
        std::string          hashHex;
    };

    std::vector<JobResult> results(canonicalKeys.size());
    std::mutex errMutex;
    bool anyFailed = false;

    unsigned numThreads = std::max(1u, std::min<unsigned>(std::thread::hardware_concurrency(), static_cast<unsigned>(canonicalKeys.size())));
    std::atomic<size_t> nextJob{0};

    auto worker = [&]() {
        while (true)
        {
            size_t idx = nextJob.fetch_add(1);
            if (idx >= canonicalKeys.size())
                break;

            uint32_t key = canonicalKeys[idx];
            fs::path spvPath = tempDir / (wave32Name + "_" + std::to_string(key) + ".spv");

            std::ostringstream cmd;
            cmd << "\"" << glslangExe << "\" --target-env vulkan1.2 -S comp -Os"
                << " -DFFX_GLSL=1 -DFFX_GPU=1"
                << " -DFFX_HALF=" << halfMode
                << " -DFFX_FSR3UPSCALER_OPTION_UPSAMPLE_SAMPLERS_USE_DATA_HALF=0"
                << " -DFFX_FSR3UPSCALER_OPTION_ACCUMULATE_SAMPLERS_USE_DATA_HALF=0"
                << " -DFFX_FSR3UPSCALER_OPTION_REPROJECT_SAMPLERS_USE_DATA_HALF=1"
                << " -DFFX_FSR3UPSCALER_OPTION_POSTPROCESSLOCKSTATUS_SAMPLERS_USE_DATA_HALF=0"
                << " -DFFX_FSR3UPSCALER_OPTION_UPSAMPLE_USE_LANCZOS_TYPE=2";

            for (uint32_t bit = 0; bit < kPermOptions.size(); ++bit)
            {
                cmd << " -D" << kPermOptions[bit] << "=" << ((key >> bit) & 1u);
            }
            for (const auto& inc : includeDirs)
            {
                cmd << " \"-I" << inc.string() << "\"";
            }
            cmd << " -o \"" << spvPath.string() << "\" \"" << shaderPath.string() << "\"";

            int rc = std::system(cmd.str().c_str());
            if (rc != 0)
            {
                std::lock_guard<std::mutex> lock(errMutex);
                std::cerr << "glslangValidator failed for " << wave32Name << " key=" << key << "\n";
                anyFailed = true;
                continue;
            }

            std::ifstream ifs(spvPath, std::ios::binary | std::ios::ate);
            if (!ifs.is_open())
            {
                std::lock_guard<std::mutex> lock(errMutex);
                std::cerr << "Failed to open compiled SPIR-V: " << spvPath << "\n";
                anyFailed = true;
                continue;
            }
            std::streamsize size = ifs.tellg();
            ifs.seekg(0);
            std::vector<uint8_t> bytes(static_cast<size_t>(size));
            ifs.read(reinterpret_cast<char*>(bytes.data()), size);
            ifs.close();
            std::error_code ec;
            fs::remove(spvPath, ec);

            ReflectionData refl;
            if (!reflectSpirv(bytes, refl))
            {
                std::lock_guard<std::mutex> lock(errMutex);
                std::cerr << "SPIRV-Reflect failed for " << wave32Name << " key=" << key << "\n";
                anyFailed = true;
                continue;
            }

            results[idx].key = key;
            results[idx].hashHex = fnv1a128_hex(bytes);
            results[idx].spirv = std::move(bytes);
            results[idx].reflection = std::move(refl);
            results[idx].ok = true;
        }
    };

    std::vector<std::thread> threads;
    for (unsigned t = 0; t < numThreads; ++t)
        threads.emplace_back(worker);
    for (auto& t : threads)
        t.join();

    if (anyFailed)
        return false;

    std::unordered_map<std::string, uint32_t> hashToIdx;
    std::vector<CompiledVariant> uniques;
    std::unordered_map<uint32_t, uint32_t> canonicalKeyToIdx;

    for (auto& r : results)
    {
        if (!r.ok)
            return false;
        auto it = hashToIdx.find(r.hashHex);
        uint32_t uIdx = 0;
        if (it == hashToIdx.end())
        {
            uIdx = static_cast<uint32_t>(uniques.size());
            hashToIdx[r.hashHex] = uIdx;
            CompiledVariant cv{r.hashHex, std::move(r.spirv), std::move(r.reflection)};
            if (!writeBinaryHeader(outDir, wave32Name, cv))
                return false;
            uniques.push_back(std::move(cv));
        }
        else
        {
            uIdx = it->second;
        }
        canonicalKeyToIdx[r.key] = uIdx;
    }

    std::array<uint32_t, 64> indirection{};
    for (uint32_t k = 0; k < 64; ++k)
    {
        uint32_t canon = k & usedMask;
        indirection[k] = canonicalKeyToIdx.at(canon);
    }

    // In Vulkan GLSL, wave32 and wave64 share identical SPIR-V bytecode (subgroup size is controlled
    // at VkComputePipelineCreateInfo time via VK_EXT_subgroup_size_control), so both permutation
    // headers reference the exact same deduplicated binary headers.
    if (!writePermutationsHeader(outDir, wave32Name, wave32Name, uniques, indirection))
        return false;
    if (!writePermutationsHeader(outDir, wave64Name, wave32Name, uniques, indirection))
        return false;
    return true;
}

int main(int argc, char** argv)
{
    if (argc < 5)
    {
        std::cerr << "Usage: ffx_sc_tool <glslang_exe> <sdk_root> <output_dir> <temp_dir>\n";
        return 1;
    }

    std::string glslangExe = argv[1];
    fs::path sdkRoot = argv[2];
    fs::path outDir = argv[3];
    fs::path tempDir = argv[4];

    fs::create_directories(outDir);
    fs::create_directories(tempDir);

    fs::path shadersDir = sdkRoot / "sdk/src/backends/vk/shaders/fsr3upscaler";
    fs::path gpuDir = sdkRoot / "sdk/include/FidelityFX/gpu";
    std::vector<fs::path> includeDirs = {
        gpuDir,
        gpuDir / "fsr3upscaler",
    };

    static const std::array<const char*, 10> kPassNames = {
        "ffx_fsr3upscaler_accumulate_pass",
        "ffx_fsr3upscaler_autogen_reactive_pass",
        "ffx_fsr3upscaler_debug_view_pass",
        "ffx_fsr3upscaler_luma_instability_pass",
        "ffx_fsr3upscaler_luma_pyramid_pass",
        "ffx_fsr3upscaler_prepare_inputs_pass",
        "ffx_fsr3upscaler_prepare_reactivity_pass",
        "ffx_fsr3upscaler_rcas_pass",
        "ffx_fsr3upscaler_shading_change_pass",
        "ffx_fsr3upscaler_shading_change_pyramid_pass",
    };

    for (const char* passName : kPassNames)
    {
        fs::path shaderPath = shadersDir / (std::string(passName) + ".glsl");
        uint32_t usedMask = detectUsedOptionMask(shaderPath, includeDirs);
        for (int halfMode : {0, 1})
        {
            if (!compilePassHalfMode(glslangExe, shaderPath, passName, halfMode, includeDirs, outDir, tempDir, usedMask))
            {
                std::cerr << "Failed compiling pass " << passName << " (half=" << halfMode << ")\n";
                return 1;
            }
        }
    }

    return 0;
}
