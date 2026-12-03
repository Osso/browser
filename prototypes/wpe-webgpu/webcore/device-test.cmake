# Both private tests use the same WebCore resource backings. No page-facing
# device factory or installation target uses them.
set(device_sources "${WPE_WEBGPU_PROTOTYPE}/webcore")
add_library(WPEWebGPUTestBackings OBJECT EXCLUDE_FROM_ALL
    "${device_sources}/WPEWebGPUDevice.cpp"
    "${device_sources}/WPEWebGPUCommandEncoder.cpp"
    "${device_sources}/WPEWebGPUBuffer.cpp"
    "${device_sources}/WPEWebGPUQueue.cpp"
    "${device_sources}/WPEWebGPUShaderModule.cpp"
    "${device_sources}/WPEWebGPURenderPipeline.cpp"
    "${device_sources}/WPEWebGPUTexture.cpp"
)
target_include_directories(WPEWebGPUTestBackings PUBLIC $<TARGET_PROPERTY:WebKit,INCLUDE_DIRECTORIES>)
target_compile_definitions(WPEWebGPUTestBackings PUBLIC $<TARGET_PROPERTY:WebKit,COMPILE_DEFINITIONS>)
target_link_libraries(WPEWebGPUTestBackings PUBLIC WTF bmalloc "${WPE_WEBGPU_NATIVE}")
add_dependencies(WPEWebGPUTestBackings WebKit)

add_executable(WPEWebGPUDeviceTest EXCLUDE_FROM_ALL
    "${device_sources}/WPEWebGPUDeviceTest.cpp"
    "${device_sources}/WPEWebGPUPrivateDevice.cpp"
    "${device_sources}/WPEWebGPUPrivateDeviceTest.cpp"
    "${device_sources}/WPEWebGPUShaderModuleTest.cpp"
    "${device_sources}/WPEWebGPUPipelineTest.cpp"
    "${device_sources}/WPEWebGPURenderPipelineTest.cpp"
    "${device_sources}/WPEWebGPURenderPassTest.cpp"
    "${device_sources}/WPEWebGPUTextureTest.cpp"
    "${device_sources}/WPEWebGPUTextureCopyTest.cpp"
)
target_link_libraries(WPEWebGPUDeviceTest PRIVATE WPEWebGPUTestBackings WTF bmalloc)

add_executable(WPEWebGPUFrameTest EXCLUDE_FROM_ALL "${device_sources}/WPEWebGPUFrameTest.cpp")
target_link_libraries(WPEWebGPUFrameTest PRIVATE WPEWebGPUTestBackings WTF bmalloc GLib::GioUnix)
