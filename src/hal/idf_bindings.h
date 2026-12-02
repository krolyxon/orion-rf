// Extra ESP-IDF headers that `esp-idf-sys` does not include in its default
// binding set (its `bindings.h` covers the common system/heap/driver APIs but
// not `esp_chip_info.h`).
//
// Registered in `Cargo.toml` as a header-only extra component, so these
// declarations are merged into the root `esp_idf_sys` bindings (no component
// is built, and no separate `bindings_module` is needed).

#pragma once

#include "esp_chip_info.h"
