from conan import ConanFile
from conan.tools.layout import basic_layout


class Laid(ConanFile):
    settings = "os", "arch", "compiler", "build_type"
    requires = "ourmod/1.0"
    tool_requires = "gentool/1.0"

    def layout(self):
        basic_layout(self)
