# WebKit's private symbols are hidden. Link the same backings into the probes.
include("${WPE_WEBGPU_PROTOTYPE}/webcore/surface-sources.cmake")
add_library(WPEWebGPUTestBackings OBJECT EXCLUDE_FROM_ALL ${WPEWebGPUSurface_SOURCES})
target_include_directories(WPEWebGPUTestBackings PUBLIC $<TARGET_PROPERTY:WebKit,INCLUDE_DIRECTORIES>)
target_compile_definitions(WPEWebGPUTestBackings PUBLIC $<TARGET_PROPERTY:WebKit,COMPILE_DEFINITIONS>)
target_link_libraries(WPEWebGPUTestBackings PUBLIC WTF bmalloc "${WPE_WEBGPU_NATIVE}")
add_dependencies(WPEWebGPUTestBackings WebKit)

add_executable(WPEWebGPUDeviceTest EXCLUDE_FROM_ALL
    "${device_sources}/WPEWebGPUDeviceTest.cpp"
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
