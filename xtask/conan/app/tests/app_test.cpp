#include <cstdlib>
#include <fmt/core.h>
#include <zlib.h>

int main() {
    const char *module = std::getenv("OUR_MODULE_PATH");
    fmt::print("test: zlib {} OUR_MODULE_PATH={}\n", zlibVersion(), module ? module : "(unset)");
    return module ? 0 : 1;
}
