set(device_sources "${WPE_WEBGPU_PROTOTYPE}/webcore")
set(WPEWebGPUSurface_SOURCES
    "${device_sources}/WPEWebGPUDevice.cpp"
    "${device_sources}/WPEWebGPUPrivateDevice.cpp"
    "${device_sources}/WPEWebGPUSurface.cpp"
    "${device_sources}/WPEWebGPUCommandEncoder.cpp"
    "${device_sources}/WPEWebGPUBuffer.cpp"
    "${device_sources}/WPEWebGPUBindingLayoutEntries.cpp"
    "${device_sources}/WPEWebGPUSampler.cpp"
    "${device_sources}/WPEWebGPUBundleErrors.cpp"
    "${device_sources}/WPEWebGPUPipelineErrors.cpp"
    "${device_sources}/WPEWebGPUStorageErrors.cpp"
    "${device_sources}/WPEWebGPUQueue.cpp"
    "${device_sources}/WPEWebGPUShaderModule.cpp"
    "${device_sources}/WPEWebGPURenderPipeline.cpp"
    "${device_sources}/WPEWebGPUTexture.cpp"
)
