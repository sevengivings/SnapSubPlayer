cmake_minimum_required(VERSION 3.22.1)
project("snapsub_vr" LANGUAGES CXX)

find_package(OpenXR REQUIRED CONFIG)

add_library(snapsub_vr SHARED vr_player_jni.cpp)

target_compile_features(snapsub_vr PRIVATE cxx_std_17)
target_link_libraries(
    snapsub_vr
    PRIVATE
    OpenXR::openxr_loader
    android
    log
    EGL
    GLESv3
)
