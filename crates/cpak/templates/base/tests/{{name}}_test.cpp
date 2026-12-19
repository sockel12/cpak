#include "{{name}}/{{name}}.hpp"

#include <gtest/gtest.h>

TEST(Greeting, NamesThePackage) {
    EXPECT_EQ("Hello from {{name}}!", {{ident}}::greeting());
}
