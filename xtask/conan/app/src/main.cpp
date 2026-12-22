#include <cstdlib>
#include <fmt/core.h>
#include <zlib.h>

#include "gen.hpp"

int main() {
    const char *module = std::getenv("OUR_MODULE_PATH");
    fmt::print("fmt {} zlib {} OUR_MODULE_PATH={}\n", FMT_VERSION, zlibVersion(),
               module ? module : "(unset)");
    fmt::print("{}\n", GENERATED);
}
