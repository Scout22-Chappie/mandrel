cmake_minimum_required(VERSION 3.25)
project(MandrelInterop LANGUAGES CXX)

# Optional acceptance consumer, not a dependency of Mandrel. Keep the build
# directory and all SDK output outside the source tree.
if(SW_SOURCE)
  set(SW_BUILD_ANIMATION ON)
  set(SW_BUILD_IMPORTERS ON)
  set(SW_BUILD_ASSET_TOOL ON)
  add_subdirectory("${SW_SOURCE}/engine" importer)
  get_directory_property(StrataWeave_REVISION DIRECTORY "${SW_SOURCE}/engine" DEFINITION SW_REVISION)
  get_directory_property(StrataWeave_VERSION DIRECTORY "${SW_SOURCE}/engine" DEFINITION PROJECT_VERSION)
  set_target_properties(sw-asset PROPERTIES RUNTIME_OUTPUT_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}")
else()
  find_package(StrataWeave CONFIG REQUIRED COMPONENTS Importers)
endif()

add_executable(sw-probe probe.cpp)
target_link_libraries(sw-probe PRIVATE StrataWeave::GLTF)
target_compile_definitions(sw-probe PRIVATE
  SDK_REVISION="${StrataWeave_REVISION}" SDK_VERSION="${StrataWeave_VERSION}")
