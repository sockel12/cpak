#include <cstdio>
#include <cstdlib>

#include "gen.hpp"

int main() {
    const char *module = std::getenv("OUR_MODULE_PATH");
    std::printf("laid OUR_MODULE_PATH=%s\n%s\n", module ? module : "(unset)", GENERATED);
}
