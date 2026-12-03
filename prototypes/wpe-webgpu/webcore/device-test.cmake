# Use WebKit's configured headers and libraries. Do not install the test or
# expose the experimental device through WebKit's page-facing factory.
set(device_sources "${WPE_WEBGPU_PROTOTYPE}/webcore")
add_executable(WPEWebGPUDeviceTest EXCLUDE_FROM_ALL
    "${device_sources}/WPEWebGPUDeviceTest.cpp"
    "${device_sources}/WPEWebGPUDevice.cpp"
    "${device_sources}/WPEWebGPUCommandEncoder.cpp"
    "${device_sources}/WPEWebGPUBuffer.cpp"
    "${device_sources}/WPEWebGPUQueue.cpp"
    "${device_sources}/WPEWebGPUShaderModule.cpp"
    "${device_sources}/WPEWebGPUShaderModuleTest.cpp"
    "${device_sources}/WPEWebGPUPipelineTest.cpp"
    "${device_sources}/WPEWebGPURenderPipeline.cpp"
    "${device_sources}/WPEWebGPURenderPipelineTest.cpp"
    "${device_sources}/WPEWebGPURenderPassTest.cpp"
    "${device_sources}/WPEWebGPUTexture.cpp"
    "${device_sources}/WPEWebGPUTextureTest.cpp"
    "${device_sources}/WPEWebGPUTextureCopyTest.cpp"
)
target_include_directories(WPEWebGPUDeviceTest PRIVATE $<TARGET_PROPERTY:WebKit,INCLUDE_DIRECTORIES>)
target_compile_definitions(WPEWebGPUDeviceTest PRIVATE $<TARGET_PROPERTY:WebKit,COMPILE_DEFINITIONS>)
target_link_libraries(WPEWebGPUDeviceTest PRIVATE WTF bmalloc "${WPE_WEBGPU_NATIVE}")
add_dependencies(WPEWebGPUDeviceTest WebKit)
