// Portable C++17 implementation of AMD FidelityFX API (`ffx_api` v1.1) for Vulkan FSR 3.1
// Temporal Upscaling (`ffxUpscale`). Exposes the official `ffxCreateContext`, `ffxDestroyContext`,
// `ffxConfigure`, `ffxQuery`, and `ffxDispatch` C entry points on top of AMD's official
// `ffx_fsr3upscaler` + `ffx_backend_vk` without Windows/D3D12 COM dependencies.

#include <cstdlib>
#include <cstring>
#include <new>

#include <vulkan/vulkan.h>

#include <FidelityFX/host/backends/vk/ffx_vk.h>
#include <FidelityFX/host/ffx_error.h>
#include <FidelityFX/host/ffx_fsr3upscaler.h>
#include <FidelityFX/host/ffx_message.h>
#include <FidelityFX/host/ffx_types.h>
#include <FidelityFX/gpu/fsr3/ffx_fsr3_resources.h>

#include <ffx_api/ffx_api.h>
#include <ffx_api/ffx_api_types.h>
#include <ffx_api/ffx_upscale.h>
#include <ffx_api/vk/ffx_api_vk.h>

// Portable message callback implementation (AMD's stock ffx_message.cpp is a no-op on non-Windows).
static ffxMessageCallback g_ffxMessageCallback = nullptr;
static uint32_t           g_ffxMessageDebugLevel = 0;

extern "C" void ffxSetPrintMessageCallback(ffxMessageCallback callback, uint32_t debugLevel)
{
    g_ffxMessageCallback   = callback;
    g_ffxMessageDebugLevel = debugLevel;
}

extern "C" void ffxPrintMessage(uint32_t type, const wchar_t* message)
{
    if (g_ffxMessageCallback && message)
    {
        g_ffxMessageCallback(type, message);
    }
}

// Frame Generation swapchain is intentionally omitted (FSR 3.1 Temporal Upscaling only).
// `ffxGetInterfaceVK` still binds this function pointer into `FfxInterface`.
extern "C" FfxErrorCode ffxSetFrameGenerationConfigToSwapchainVK(FfxFrameGenerationConfig const*)
{
    return FFX_ERROR_INVALID_ARGUMENT;
}

namespace {

struct UpscaleContextInternal
{
    FfxInterface           backendInterface;
    FfxResourceInternal    sharedResources[FFX_FSR3_RESOURCE_IDENTIFIER_COUNT];
    FfxFsr3UpscalerContext context;
    ffxApiMessage          fpMessage;
    uint32_t               debugLevel;
};

void* allocMem(const ffxAllocationCallbacks* memCb, uint64_t size)
{
    if (memCb && memCb->alloc)
        return memCb->alloc(memCb->pUserData, size);
    return std::malloc(static_cast<size_t>(size));
}

void deallocMem(const ffxAllocationCallbacks* memCb, void* ptr)
{
    if (!ptr)
        return;
    if (memCb && memCb->dealloc)
        memCb->dealloc(memCb->pUserData, ptr);
    else
        std::free(ptr);
}

ffxReturnCode_t convertError(FfxErrorCode err)
{
    if (err == FFX_OK)
        return FFX_API_RETURN_OK;
    if (err == FFX_ERROR_INVALID_POINTER || err == FFX_ERROR_INVALID_ARGUMENT || err == FFX_ERROR_INVALID_ENUM ||
        err == FFX_ERROR_OUT_OF_RANGE)
        return FFX_API_RETURN_ERROR_PARAMETER;
    if (err == FFX_ERROR_OUT_OF_MEMORY || err == FFX_ERROR_INSUFFICIENT_MEMORY)
        return FFX_API_RETURN_ERROR_MEMORY;
    return FFX_API_RETURN_ERROR_RUNTIME_ERROR;
}

uint32_t convertCreateFlags(uint32_t apiFlags)
{
    uint32_t out = 0;
    if (apiFlags & FFX_UPSCALE_ENABLE_HIGH_DYNAMIC_RANGE)
        out |= FFX_FSR3UPSCALER_ENABLE_HIGH_DYNAMIC_RANGE;
    if (apiFlags & FFX_UPSCALE_ENABLE_DISPLAY_RESOLUTION_MOTION_VECTORS)
        out |= FFX_FSR3UPSCALER_ENABLE_DISPLAY_RESOLUTION_MOTION_VECTORS;
    if (apiFlags & FFX_UPSCALE_ENABLE_MOTION_VECTORS_JITTER_CANCELLATION)
        out |= FFX_FSR3UPSCALER_ENABLE_MOTION_VECTORS_JITTER_CANCELLATION;
    if (apiFlags & FFX_UPSCALE_ENABLE_DEPTH_INVERTED)
        out |= FFX_FSR3UPSCALER_ENABLE_DEPTH_INVERTED;
    if (apiFlags & FFX_UPSCALE_ENABLE_DEPTH_INFINITE)
        out |= FFX_FSR3UPSCALER_ENABLE_DEPTH_INFINITE;
    if (apiFlags & FFX_UPSCALE_ENABLE_AUTO_EXPOSURE)
        out |= FFX_FSR3UPSCALER_ENABLE_AUTO_EXPOSURE;
    if (apiFlags & FFX_UPSCALE_ENABLE_DYNAMIC_RESOLUTION)
        out |= FFX_FSR3UPSCALER_ENABLE_DYNAMIC_RESOLUTION;
    if (apiFlags & FFX_UPSCALE_ENABLE_DEBUG_CHECKING)
        out |= FFX_FSR3UPSCALER_ENABLE_DEBUG_CHECKING;
    return out;
}

FfxResource convertResource(const FfxApiResource& src)
{
    FfxResource dst             = {};
    dst.resource                = src.resource;
    dst.state                   = static_cast<FfxResourceStates>(src.state);
    dst.description.type        = static_cast<FfxResourceType>(src.description.type);
    dst.description.format      = static_cast<FfxSurfaceFormat>(src.description.format);
    dst.description.width       = src.description.width;
    dst.description.height      = src.description.height;
    dst.description.depth       = src.description.depth;
    dst.description.mipCount    = src.description.mipCount;
    dst.description.flags       = static_cast<FfxResourceFlags>(src.description.flags);
    dst.description.usage       = static_cast<FfxResourceUsage>(src.description.usage);
    return dst;
}

FfxFsr3UpscalerQualityMode convertQualityMode(uint32_t q)
{
    switch (q)
    {
    case FFX_UPSCALE_QUALITY_MODE_NATIVEAA:
        return FFX_FSR3UPSCALER_QUALITY_MODE_NATIVEAA;
    case FFX_UPSCALE_QUALITY_MODE_QUALITY:
        return FFX_FSR3UPSCALER_QUALITY_MODE_QUALITY;
    case FFX_UPSCALE_QUALITY_MODE_BALANCED:
        return FFX_FSR3UPSCALER_QUALITY_MODE_BALANCED;
    case FFX_UPSCALE_QUALITY_MODE_PERFORMANCE:
        return FFX_FSR3UPSCALER_QUALITY_MODE_PERFORMANCE;
    case FFX_UPSCALE_QUALITY_MODE_ULTRA_PERFORMANCE:
        return FFX_FSR3UPSCALER_QUALITY_MODE_ULTRA_PERFORMANCE;
    default:
        return FFX_FSR3UPSCALER_QUALITY_MODE_QUALITY;
    }
}

const ffxCreateBackendVKDesc* findVkBackendDesc(const ffxApiHeader* header)
{
    for (const ffxApiHeader* it = header; it != nullptr; it = it->pNext)
    {
        if (it->type == FFX_API_CREATE_CONTEXT_DESC_TYPE_BACKEND_VK)
            return reinterpret_cast<const ffxCreateBackendVKDesc*>(it);
    }
    return nullptr;
}

} // namespace

extern "C" {

ffxReturnCode_t ffxCreateContext(
    ffxContext* context,
    ffxCreateContextDescHeader* desc,
    const ffxAllocationCallbacks* memCb)
{
    if (!context || !desc)
        return FFX_API_RETURN_ERROR_PARAMETER;
    *context = nullptr;

    if (desc->type != FFX_API_CREATE_CONTEXT_DESC_TYPE_UPSCALE)
        return FFX_API_RETURN_ERROR_UNKNOWN_DESCTYPE;

    const auto* upscaleDesc = reinterpret_cast<const ffxCreateContextDescUpscale*>(desc);
    const auto* vkDesc      = findVkBackendDesc(desc->pNext);
    if (!vkDesc || vkDesc->vkDevice == VK_NULL_HANDLE || vkDesc->vkPhysicalDevice == VK_NULL_HANDLE || !vkDesc->vkDeviceProcAddr)
        return FFX_API_RETURN_ERROR_PARAMETER;

    void* rawMem = allocMem(memCb, sizeof(UpscaleContextInternal));
    if (!rawMem)
        return FFX_API_RETURN_ERROR_MEMORY;
    std::memset(rawMem, 0, sizeof(UpscaleContextInternal));
    auto* internal = new (rawMem) UpscaleContextInternal{};
    internal->fpMessage = upscaleDesc->fpMessage;

    VkDeviceContext deviceContext = {
        vkDesc->vkDevice,
        vkDesc->vkPhysicalDevice,
        vkDesc->vkDeviceProcAddr,
    };
    FfxDevice ffxDevice = ffxGetDeviceVK(&deviceContext);

    const size_t scratchSize = ffxGetScratchMemorySizeVK(vkDesc->vkPhysicalDevice, 1);
    void* scratchBuf = allocMem(memCb, scratchSize);
    if (!scratchBuf)
    {
        deallocMem(memCb, internal);
        return FFX_API_RETURN_ERROR_MEMORY;
    }
    std::memset(scratchBuf, 0, scratchSize);

    FfxErrorCode rc = ffxGetInterfaceVK(&internal->backendInterface, ffxDevice, scratchBuf, scratchSize, 1);
    if (rc != FFX_OK)
    {
        deallocMem(memCb, scratchBuf);
        deallocMem(memCb, internal);
        return convertError(rc);
    }

    FfxFsr3UpscalerContextDescription initParams = {};
    initParams.backendInterface      = internal->backendInterface;
    initParams.maxRenderSize.width   = upscaleDesc->maxRenderSize.width;
    initParams.maxRenderSize.height  = upscaleDesc->maxRenderSize.height;
    initParams.maxUpscaleSize.width  = upscaleDesc->maxUpscaleSize.width;
    initParams.maxUpscaleSize.height = upscaleDesc->maxUpscaleSize.height;
    initParams.flags                 = convertCreateFlags(upscaleDesc->flags);
    initParams.fpMessage             = reinterpret_cast<FfxFsr3UpscalerMessage>(upscaleDesc->fpMessage);

    rc = ffxFsr3UpscalerContextCreate(&internal->context, &initParams);
    if (rc != FFX_OK)
    {
        deallocMem(memCb, scratchBuf);
        deallocMem(memCb, internal);
        return convertError(rc);
    }

    ffxFsr3UpscalerSetGlobalDebugMessage(reinterpret_cast<ffxMessageCallback>(upscaleDesc->fpMessage), 0);

    FfxFsr3UpscalerSharedResourceDescriptions sharedDescs = {};
    rc = ffxFsr3UpscalerGetSharedResourceDescriptions(&internal->context, &sharedDescs);
    if (rc == FFX_OK)
    {
        rc = internal->backendInterface.fpCreateResource(
            &internal->backendInterface,
            &sharedDescs.dilatedDepth,
            0,
            &internal->sharedResources[FFX_FSR3_RESOURCE_IDENTIFIER_DILATED_DEPTH_0]);
    }
    if (rc == FFX_OK)
    {
        rc = internal->backendInterface.fpCreateResource(
            &internal->backendInterface,
            &sharedDescs.dilatedMotionVectors,
            0,
            &internal->sharedResources[FFX_FSR3_RESOURCE_IDENTIFIER_DILATED_MOTION_VECTORS_0]);
    }
    if (rc == FFX_OK)
    {
        rc = internal->backendInterface.fpCreateResource(
            &internal->backendInterface,
            &sharedDescs.reconstructedPrevNearestDepth,
            0,
            &internal->sharedResources[FFX_FSR3_RESOURCE_IDENTIFIER_RECONSTRUCTED_PREVIOUS_NEAREST_DEPTH_0]);
    }

    if (rc != FFX_OK)
    {
        for (uint32_t i = 0; i < FFX_FSR3_RESOURCE_IDENTIFIER_COUNT; ++i)
        {
            if (internal->sharedResources[i].internalIndex != 0)
            {
                internal->backendInterface.fpDestroyResource(&internal->backendInterface, internal->sharedResources[i], 0);
            }
        }
        ffxFsr3UpscalerContextDestroy(&internal->context);
        deallocMem(memCb, scratchBuf);
        deallocMem(memCb, internal);
        return convertError(rc);
    }

    *context = internal;
    return FFX_API_RETURN_OK;
}

ffxReturnCode_t ffxDestroyContext(
    ffxContext* context,
    const ffxAllocationCallbacks* memCb)
{
    if (!context || !*context)
        return FFX_API_RETURN_ERROR_PARAMETER;

    auto* internal = reinterpret_cast<UpscaleContextInternal*>(*context);
    for (uint32_t i = 0; i < FFX_FSR3_RESOURCE_IDENTIFIER_COUNT; ++i)
    {
        internal->backendInterface.fpDestroyResource(&internal->backendInterface, internal->sharedResources[i], 0);
    }

    FfxErrorCode rc = ffxFsr3UpscalerContextDestroy(&internal->context);
    void* scratchBuf = internal->backendInterface.scratchBuffer;
    internal->~UpscaleContextInternal();
    deallocMem(memCb, scratchBuf);
    deallocMem(memCb, internal);
    *context = nullptr;
    return convertError(rc);
}

ffxReturnCode_t ffxConfigure(
    ffxContext* context,
    const ffxConfigureDescHeader* desc)
{
    if (!context || !*context || !desc)
        return FFX_API_RETURN_ERROR_PARAMETER;

    auto* internal = reinterpret_cast<UpscaleContextInternal*>(*context);
    switch (desc->type)
    {
    case FFX_API_CONFIGURE_DESC_TYPE_UPSCALE_KEYVALUE:
    {
        const auto* kv = reinterpret_cast<const ffxConfigureDescUpscaleKeyValue*>(desc);
        return convertError(ffxFsr3UpscalerSetConstant(
            &internal->context,
            static_cast<FfxFsr3UpscalerConfigureKey>(kv->key),
            kv->ptr));
    }
    case FFX_API_CONFIGURE_DESC_TYPE_GLOBALDEBUG1:
    {
        const auto* dbg = reinterpret_cast<const ffxConfigureDescGlobalDebug1*>(desc);
        internal->fpMessage  = dbg->fpMessage;
        internal->debugLevel = dbg->debugLevel;
        return convertError(ffxFsr3UpscalerSetGlobalDebugMessage(
            reinterpret_cast<ffxMessageCallback>(dbg->fpMessage),
            dbg->debugLevel));
    }
    default:
        return FFX_API_RETURN_ERROR_UNKNOWN_DESCTYPE;
    }
}

ffxReturnCode_t ffxQuery(
    ffxContext* context,
    ffxQueryDescHeader* header)
{
    if (!header)
        return FFX_API_RETURN_ERROR_PARAMETER;

    switch (header->type)
    {
    case FFX_API_QUERY_DESC_TYPE_UPSCALE_GETUPSCALERATIOFROMQUALITYMODE:
    {
        auto* q = reinterpret_cast<ffxQueryDescUpscaleGetUpscaleRatioFromQualityMode*>(header);
        if (q->pOutUpscaleRatio)
            *q->pOutUpscaleRatio = ffxFsr3UpscalerGetUpscaleRatioFromQualityMode(convertQualityMode(q->qualityMode));
        return FFX_API_RETURN_OK;
    }
    case FFX_API_QUERY_DESC_TYPE_UPSCALE_GETRENDERRESOLUTIONFROMQUALITYMODE:
    {
        auto* q = reinterpret_cast<ffxQueryDescUpscaleGetRenderResolutionFromQualityMode*>(header);
        uint32_t rw = 0, rh = 0;
        FfxErrorCode rc = ffxFsr3UpscalerGetRenderResolutionFromQualityMode(
            &rw, &rh, q->displayWidth, q->displayHeight, convertQualityMode(q->qualityMode));
        if (rc != FFX_OK)
            return convertError(rc);
        if (q->pOutRenderWidth)
            *q->pOutRenderWidth = rw;
        if (q->pOutRenderHeight)
            *q->pOutRenderHeight = rh;
        return FFX_API_RETURN_OK;
    }
    case FFX_API_QUERY_DESC_TYPE_UPSCALE_GETJITTERPHASECOUNT:
    {
        auto* q = reinterpret_cast<ffxQueryDescUpscaleGetJitterPhaseCount*>(header);
        if (q->pOutPhaseCount)
            *q->pOutPhaseCount = ffxFsr3UpscalerGetJitterPhaseCount(
                static_cast<int32_t>(q->renderWidth),
                static_cast<int32_t>(q->displayWidth));
        return FFX_API_RETURN_OK;
    }
    case FFX_API_QUERY_DESC_TYPE_UPSCALE_GETJITTEROFFSET:
    {
        auto* q = reinterpret_cast<ffxQueryDescUpscaleGetJitterOffset*>(header);
        float jx = 0.0f, jy = 0.0f;
        FfxErrorCode rc = ffxFsr3UpscalerGetJitterOffset(&jx, &jy, q->index, q->phaseCount);
        if (rc != FFX_OK)
            return convertError(rc);
        if (q->pOutX)
            *q->pOutX = jx;
        if (q->pOutY)
            *q->pOutY = jy;
        return FFX_API_RETURN_OK;
    }
    case FFX_API_QUERY_DESC_TYPE_UPSCALE_GPU_MEMORY_USAGE:
    {
        if (!context || !*context)
            return FFX_API_RETURN_ERROR_PARAMETER;
        auto* internal = reinterpret_cast<UpscaleContextInternal*>(*context);
        auto* q = reinterpret_cast<ffxQueryDescUpscaleGetGPUMemoryUsage*>(header);
        return convertError(ffxFsr3UpscalerContextGetGpuMemoryUsage(
            &internal->context,
            reinterpret_cast<FfxEffectMemoryUsage*>(q->gpuMemoryUsageUpscaler)));
    }
    case FFX_API_QUERY_DESC_TYPE_GET_PROVIDER_VERSION:
    {
        auto* q = reinterpret_cast<ffxQueryGetProviderVersion*>(header);
        q->versionId = (uint64_t(0xF5A5CA1EULL) << 32) |
                       uint64_t(FFX_SDK_MAKE_VERSION(
                           FFX_FSR3UPSCALER_VERSION_MAJOR,
                           FFX_FSR3UPSCALER_VERSION_MINOR,
                           FFX_FSR3UPSCALER_VERSION_PATCH));
        q->versionName = "3.1.4";
        return FFX_API_RETURN_OK;
    }
    default:
        return FFX_API_RETURN_ERROR_UNKNOWN_DESCTYPE;
    }
}

ffxReturnCode_t ffxDispatch(
    ffxContext* context,
    const ffxDispatchDescHeader* header)
{
    if (!context || !*context || !header)
        return FFX_API_RETURN_ERROR_PARAMETER;

    auto* internal = reinterpret_cast<UpscaleContextInternal*>(*context);
    switch (header->type)
    {
    case FFX_API_DISPATCH_DESC_TYPE_UPSCALE:
    {
        const auto* desc = reinterpret_cast<const ffxDispatchDescUpscale*>(header);
        FfxFsr3UpscalerDispatchDescription params = {};
        params.commandList                = desc->commandList;
        params.color                      = convertResource(desc->color);
        params.depth                      = convertResource(desc->depth);
        params.motionVectors              = convertResource(desc->motionVectors);
        params.exposure                   = convertResource(desc->exposure);
        params.reactive                   = convertResource(desc->reactive);
        params.transparencyAndComposition = convertResource(desc->transparencyAndComposition);
        params.output                     = convertResource(desc->output);
        params.jitterOffset.x             = desc->jitterOffset.x;
        params.jitterOffset.y             = desc->jitterOffset.y;
        params.motionVectorScale.x        = desc->motionVectorScale.x;
        params.motionVectorScale.y        = desc->motionVectorScale.y;
        params.renderSize.width           = desc->renderSize.width;
        params.renderSize.height          = desc->renderSize.height;
        params.upscaleSize.width          = desc->upscaleSize.width;
        params.upscaleSize.height         = desc->upscaleSize.height;
        params.enableSharpening           = desc->enableSharpening;
        params.sharpness                  = desc->sharpness;
        params.frameTimeDelta             = desc->frameTimeDelta;
        params.preExposure                = desc->preExposure;
        params.reset                      = desc->reset;
        params.cameraNear                 = desc->cameraNear;
        params.cameraFar                  = desc->cameraFar;
        params.cameraFovAngleVertical     = desc->cameraFovAngleVertical;
        params.viewSpaceToMetersFactor    = desc->viewSpaceToMetersFactor;
        params.flags                      = 0;
        if (desc->flags & FFX_UPSCALE_FLAG_DRAW_DEBUG_VIEW)
            params.flags |= FFX_FSR3UPSCALER_DISPATCH_DRAW_DEBUG_VIEW;

        params.dilatedDepth = internal->backendInterface.fpGetResource(
            &internal->backendInterface,
            internal->sharedResources[FFX_FSR3_RESOURCE_IDENTIFIER_DILATED_DEPTH_0]);
        params.dilatedMotionVectors = internal->backendInterface.fpGetResource(
            &internal->backendInterface,
            internal->sharedResources[FFX_FSR3_RESOURCE_IDENTIFIER_DILATED_MOTION_VECTORS_0]);
        params.reconstructedPrevNearestDepth = internal->backendInterface.fpGetResource(
            &internal->backendInterface,
            internal->sharedResources[FFX_FSR3_RESOURCE_IDENTIFIER_RECONSTRUCTED_PREVIOUS_NEAREST_DEPTH_0]);

        return convertError(ffxFsr3UpscalerContextDispatch(&internal->context, &params));
    }
    case FFX_API_DISPATCH_DESC_TYPE_UPSCALE_GENERATEREACTIVEMASK:
    {
        const auto* desc = reinterpret_cast<const ffxDispatchDescUpscaleGenerateReactiveMask*>(header);
        FfxFsr3UpscalerGenerateReactiveDescription params = {};
        params.commandList       = desc->commandList;
        params.colorOpaqueOnly   = convertResource(desc->colorOpaqueOnly);
        params.colorPreUpscale   = convertResource(desc->colorPreUpscale);
        params.outReactive       = convertResource(desc->outReactive);
        params.renderSize.width  = desc->renderSize.width;
        params.renderSize.height = desc->renderSize.height;
        params.scale             = desc->scale;
        params.cutoffThreshold   = desc->cutoffThreshold;
        params.binaryValue       = desc->binaryValue;
        params.flags             = desc->flags;
        return convertError(ffxFsr3UpscalerContextGenerateReactiveMask(&internal->context, &params));
    }
    default:
        return FFX_API_RETURN_ERROR_UNKNOWN_DESCTYPE;
    }
}

} // extern "C"
