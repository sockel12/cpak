import os
from conan import ConanFile


class OurMod(ConanFile):
    name = "ourmod"
    version = "1.0"
    package_type = "unknown"

    def package(self):
        os.makedirs(os.path.join(self.package_folder, "modules"), exist_ok=True)

    def package_info(self):
        modules = os.path.join(self.package_folder, "modules")
        self.runenv_info.define_path("OUR_MODULE_PATH", modules)
        if hasattr(self, "env_info"):
            self.env_info.OUR_OLD_PATH = modules
