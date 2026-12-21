//! What fracht hands to CMake when a package is built with it: a toolchain
//! file carrying the compiler and the profile, and package files through
//! which `find_package` finds what fracht built itself.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::cxx_std::CxxStd;
use crate::layout;
use crate::toolchain::{Driver, StdFlag, Toolchain};
use crate::version::Version;

pub const PROGRAM: &str = "cmake";
pub const LISTS_FILE: &str = "CMakeLists.txt";
/// Written by CMake into its build directory when it has configured a project.
pub const CACHE_FILE: &str = "CMakeCache.txt";
/// Written by CMake into its build directory when it has installed a project.
pub const INSTALL_MANIFEST: &str = "install_manifest.txt";
/// Below the install prefix: the libraries.
pub const INSTALL_LIB_DIR: &str = "lib";

const HEADER: &str = "# Written by fracht. Changes are overwritten.\n";

/// The names of the static libraries among `files`, the files below the
/// `lib/` directory of an install, that `libs` does not name.
pub fn unnamed_libraries(files: &[String], libs: &[String]) -> Vec<String> {
    let mut unnamed: Vec<String> = files
        .iter()
        .filter_map(|file| layout::static_library_name(file))
        .filter(|name| !name.contains('/') && !libs.iter().any(|l| l == name))
        .map(str::to_owned)
        .collect();
    unnamed.sort();
    unnamed
}

pub struct ToolchainFile<'a> {
    pub toolchain: &'a Toolchain,
    /// The C++ standard of the graph; without one CMake and the compiler choose.
    pub cxx_std: Option<CxxStd>,
    /// Whether the package's C++ is compiled in the GNU dialect.
    pub cxx_gnu: bool,
    /// The flag for the package's own C standard.
    pub c_std_flag: Option<&'a StdFlag>,
    /// Optimization and debug flags of the profile, its defines as `-D` and its flags.
    /// CMake puts them after `exported_flags`, unlike a native compile.
    pub flags: &'a [String],
    /// `link-flags` of the profile.
    pub link_flags: &'a [String],
    /// `exports.flags` of the package and everything it depends on, deepest first.
    pub exported_flags: &'a [String],
    /// `exports.link-flags` of the package and everything it depends on, in link order.
    pub exported_link_flags: &'a [String],
    /// Install prefixes of the dependencies. Packages are searched nowhere else.
    pub prefix_path: &'a [PathBuf],
}

impl ToolchainFile<'_> {
    pub fn render(&self) -> String {
        let Toolchain { cxx, cc, ar, .. } = self.toolchain;
        let flags = quoted(&self.flags.join(" "));
        let prefixes = quoted(&list(self.prefix_path.iter().map(|path| path.to_string_lossy())));
        let mut text = String::from(HEADER);
        let mut set = |name: &str, value: &str, kind: &str| {
            let cache = if kind.is_empty() { String::new() } else { format!(" CACHE {kind} \"\"") };
            text.push_str(&format!("set({name} {value}{cache})\n"));
        };
        // CMake takes arguments the compiler cannot do without as further list items.
        let compiler = |driver: &Driver| {
            let args = driver.args.iter().map(|arg| format!(" {}", quoted(arg)));
            std::iter::once(quoted_path(&driver.program)).chain(args).collect::<String>()
        };
        set("CMAKE_C_COMPILER", &compiler(cc), "");
        set("CMAKE_CXX_COMPILER", &compiler(cxx), "");
        set("CMAKE_AR", &quoted_path(ar), "FILEPATH");
        if let Some(cxx_std) = self.cxx_std {
            set("CMAKE_CXX_STANDARD", cxx_std.year(), "");
            set("CMAKE_CXX_STANDARD_REQUIRED", "ON", "");
            set("CMAKE_CXX_EXTENSIONS", if self.cxx_gnu { "ON" } else { "OFF" }, "");
        }
        // CMake before 3.1 ignores the three settings above; the flag reaches every version.
        // Exported flags go into these strings and not into target properties,
        // because CMake de-duplicates those and so breaks pairs such as `-include x.h`.
        let exported = self.exported_flags.join(" ");
        let with_std = |std: Option<&StdFlag>| {
            let flag = std.map_or("", |std| std.flag.as_str());
            [flag, &exported].join(" ").trim().to_owned()
        };
        let cxx_std =
            if self.cxx_gnu { &self.toolchain.cxx_std_gnu } else { &self.toolchain.cxx_std };
        let cxx_flags = with_std(cxx_std.as_ref());
        if !cxx_flags.is_empty() {
            set("CMAKE_CXX_FLAGS", &quoted(&cxx_flags), "STRING");
        }
        let c_flags = with_std(self.c_std_flag);
        if !c_flags.is_empty() {
            set("CMAKE_C_FLAGS", &quoted(&c_flags), "STRING");
        }
        // Appended to every link line after the libraries, as for a native build.
        if !self.exported_link_flags.is_empty() {
            let link_flags = quoted(&self.exported_link_flags.join(" "));
            for language in ["C", "CXX"] {
                set(&format!("CMAKE_{language}_STANDARD_LIBRARIES"), &link_flags, "STRING");
            }
        }
        // The build type is always Release, because projects derive file names
        // from it (`libfmtd.a`). What the profile asks for is in these flags.
        set("CMAKE_C_FLAGS_RELEASE", &flags, "STRING");
        set("CMAKE_CXX_FLAGS_RELEASE", &flags, "STRING");
        // For what the project links itself, so that a sanitizer in the
        // profile's flags does not leave its programs unresolved.
        if !self.link_flags.is_empty() {
            let link_flags = quoted(&self.link_flags.join(" "));
            for kind in ["EXE", "SHARED", "MODULE"] {
                set(&format!("CMAKE_{kind}_LINKER_FLAGS_RELEASE"), &link_flags, "STRING");
            }
        }
        set("CMAKE_INSTALL_LIBDIR", INSTALL_LIB_DIR, "STRING");
        set("BUILD_SHARED_LIBS", "OFF", "BOOL");
        set("BUILD_TESTING", "OFF", "BOOL");
        set("FETCHCONTENT_FULLY_DISCONNECTED", "ON", "BOOL");
        set("CMAKE_PREFIX_PATH", &prefixes, "");
        // Packages, libraries and headers are found among the dependencies
        // and not among what happens to be installed on the machine. The
        // modes are cache entries, so a recipe's options can relax them.
        set("CMAKE_FIND_ROOT_PATH", &prefixes, "");
        for kind in ["PACKAGE", "LIBRARY", "INCLUDE"] {
            set(&format!("CMAKE_FIND_ROOT_PATH_MODE_{kind}"), "ONLY", "STRING");
        }
        set("CMAKE_FIND_PACKAGE_PREFER_CONFIG", "ON", "BOOL");
        set("CMAKE_FIND_USE_PACKAGE_REGISTRY", "OFF", "BOOL");
        set("CMAKE_FIND_PACKAGE_NO_PACKAGE_REGISTRY", "ON", "BOOL");
        set("CMAKE_FIND_PACKAGE_NO_SYSTEM_PACKAGE_REGISTRY", "ON", "BOOL");
        set("CMAKE_EXPORT_NO_PACKAGE_REGISTRY", "ON", "BOOL");
        text
    }
}

/// A package built by fracht, described so that `find_package(<name>)` in a
/// CMake project finds it as the target `<name>::<name>`.
pub struct ImportedPackage<'a> {
    pub name: &'a str,
    /// `None` for a package that consists of headers only.
    pub library: Option<&'a Path>,
    /// Its own include directories and those of everything it depends on.
    pub include_dirs: &'a [PathBuf],
    pub defines: &'a [String],
    /// Libraries and linker flags that must follow it on a link line.
    pub links: &'a [String],
}

impl ImportedPackage<'_> {
    /// Where the description goes below a prefix that `find_package` searches.
    pub fn path_below(prefix: &Path, name: &str) -> PathBuf {
        prefix.join("lib/cmake").join(name).join(format!("{name}-config.cmake"))
    }

    pub fn render(&self) -> String {
        let target = format!("{0}::{0}", self.name);
        let include_dirs = list(self.include_dirs.iter().map(|path| path.to_string_lossy()));
        let mut properties = Vec::new();
        if let Some(library) = self.library {
            properties.push(("IMPORTED_LOCATION", library.to_string_lossy().into_owned()));
        }
        properties.push(("INTERFACE_INCLUDE_DIRECTORIES", include_dirs.clone()));
        properties.push(("INTERFACE_COMPILE_DEFINITIONS", list(self.defines.iter())));
        properties.push(("INTERFACE_LINK_LIBRARIES", list(self.links.iter())));

        let kind = if self.library.is_some() { "STATIC" } else { "INTERFACE" };
        let mut text = format!(
            "{HEADER}if(NOT TARGET {target})\n  add_library({target} {kind} IMPORTED)\n  \
             set_target_properties({target} PROPERTIES"
        );
        for (property, value) in properties.iter().filter(|(_, value)| !value.is_empty()) {
            text.push_str(&format!("\n    {property} {}", quoted(value)));
        }
        text.push_str(")\nendif()\n");
        text.push_str(&format!("set({}_INCLUDE_DIRS {})\n", self.name, quoted(&include_dirs)));
        text.push_str(&format!("set({}_LIBRARIES {target})\n", self.name));
        text
    }
}

fn list<T: AsRef<str>>(items: impl Iterator<Item = T>) -> String {
    items.map(|item| item.as_ref().to_owned()).collect::<Vec<_>>().join(";")
}

fn quoted_path(path: &Path) -> String {
    quoted(&path.to_string_lossy())
}

fn quoted(text: &str) -> String {
    let mut quoted = String::from('"');
    for character in text.chars() {
        if matches!(character, '\\' | '"' | '$') {
            quoted.push('\\');
        }
        quoted.push(character);
    }
    quoted.push('"');
    quoted
}

/// A CMake version as a manifest names it: one to three numbers separated
/// by dots, such as `3.10`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct CMakeVersion {
    text: String,
    numbers: [u64; 3],
}

impl CMakeVersion {
    /// Whether `found`, the version of a cmake program, is this one or newer.
    pub fn is_met_by(&self, found: &Version) -> bool {
        [found.major, found.minor, found.patch] >= self.numbers
    }
}

impl TryFrom<String> for CMakeVersion {
    type Error = String;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let parts: Vec<&str> = text.split('.').collect();
        let number = |part: &&str| {
            let digits = !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
            digits.then(|| part.parse::<u64>().ok()).flatten()
        };
        let parsed: Vec<u64> = parts.iter().filter_map(number).collect();
        if parts.len() > 3 || parsed.len() != parts.len() {
            return Err(format!(
                "`{text}` is not a CMake version; write one to three numbers separated by dots, \
                 such as \"3.10\""
            ));
        }
        let mut numbers = [0; 3];
        numbers[..parsed.len()].copy_from_slice(&parsed);
        Ok(Self { text, numbers })
    }
}

impl fmt::Display for CMakeVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::Triple;
    use crate::toolchain::{CompilerId, Vendor};

    #[test]
    fn static_libraries_that_libs_does_not_name_are_found() {
        let files = |names: &[&str]| names.iter().map(|&name| name.to_owned()).collect::<Vec<_>>();
        let installed = files(&["libz.a", "libcm.a", "cmake", "libcm.so", "lib.a", "libx/libx.a"]);
        assert_eq!(unnamed_libraries(&installed, &[]), ["cm", "z"]);
        assert_eq!(unnamed_libraries(&installed, &files(&["cm"])), ["z"]);
        assert!(unnamed_libraries(&installed, &files(&["z", "cm"])).is_empty());
        assert!(unnamed_libraries(&files(&["cmake"]), &[]).is_empty());
    }

    #[test]
    fn toolchain_file_carries_compiler_standard_profile_and_prefixes() {
        let toolchain = Toolchain {
            cxx: Driver::new("/tc/g++".into()),
            cc: Driver::new("/tc/gcc".into()),
            ar: "/tc/ar".into(),
            id: CompilerId { vendor: Vendor::Gcc, version: [13, 2, 0] },
            target: Triple::new("x86_64-pc-linux-gnu".to_owned()),
            cxx_std: Some(StdFlag { flag: "-std=c++17".to_owned(), complete: true }),
            cxx_std_gnu: None,
            c_stds: Default::default(),
        };
        let text = ToolchainFile {
            toolchain: &toolchain,
            cxx_std: Some(CxxStd::Cxx17),
            cxx_gnu: false,
            c_std_flag: None,
            flags: &["-O2".to_owned(), "-DNDEBUG".to_owned()],
            link_flags: &[],
            exported_flags: &[],
            exported_link_flags: &[],
            prefix_path: &["/a/deps".into(), "/b/prefix".into()],
        }
        .render();
        for line in [
            "set(CMAKE_CXX_COMPILER \"/tc/g++\")",
            "set(CMAKE_AR \"/tc/ar\" CACHE FILEPATH \"\")",
            "set(CMAKE_CXX_STANDARD 17)",
            "set(CMAKE_CXX_FLAGS \"-std=c++17\" CACHE STRING \"\")",
            "set(CMAKE_CXX_FLAGS_RELEASE \"-O2 -DNDEBUG\" CACHE STRING \"\")",
            "set(CMAKE_PREFIX_PATH \"/a/deps;/b/prefix\")",
            "set(BUILD_SHARED_LIBS OFF CACHE BOOL \"\")",
        ] {
            assert!(text.contains(&format!("{line}\n")), "missing `{line}` in\n{text}");
        }
        assert!(!text.contains("CMAKE_C_FLAGS ") && !text.contains("STANDARD_LIBRARIES"), "{text}");
        assert!(!text.contains("LINKER_FLAGS"), "{text}");

        let launched = Toolchain {
            cxx: Driver { program: "/usr/bin/ccache".into(), args: vec!["g++".to_owned()] },
            ..toolchain.clone()
        };
        let text = ToolchainFile {
            toolchain: &launched,
            cxx_std: Some(CxxStd::Cxx17),
            cxx_gnu: false,
            c_std_flag: None,
            flags: &[],
            link_flags: &[],
            exported_flags: &[],
            exported_link_flags: &[],
            prefix_path: &[],
        }
        .render();
        assert!(text.contains("set(CMAKE_CXX_COMPILER \"/usr/bin/ccache\" \"g++\")\n"), "{text}");

        let exported = ["-include", "/a/cfg.h", "-include", "/b/x.h"].map(str::to_owned);
        let link_flags = ["-framework", "Cocoa"].map(str::to_owned);
        let text = ToolchainFile {
            toolchain: &toolchain,
            cxx_std: Some(CxxStd::Cxx17),
            cxx_gnu: false,
            c_std_flag: None,
            flags: &["-O0", "-DCHECKED", "-fsanitize=address"].map(str::to_owned),
            link_flags: &["-fsanitize=address".to_owned()],
            exported_flags: &exported,
            exported_link_flags: &link_flags,
            prefix_path: &[],
        }
        .render();
        for line in [
            "set(CMAKE_CXX_FLAGS \"-std=c++17 -include /a/cfg.h -include /b/x.h\" CACHE STRING \"\")",
            "set(CMAKE_C_FLAGS \"-include /a/cfg.h -include /b/x.h\" CACHE STRING \"\")",
            "set(CMAKE_C_STANDARD_LIBRARIES \"-framework Cocoa\" CACHE STRING \"\")",
            "set(CMAKE_CXX_STANDARD_LIBRARIES \"-framework Cocoa\" CACHE STRING \"\")",
            "set(CMAKE_CXX_FLAGS_RELEASE \"-O0 -DCHECKED -fsanitize=address\" CACHE STRING \"\")",
            "set(CMAKE_EXE_LINKER_FLAGS_RELEASE \"-fsanitize=address\" CACHE STRING \"\")",
            "set(CMAKE_SHARED_LINKER_FLAGS_RELEASE \"-fsanitize=address\" CACHE STRING \"\")",
            "set(CMAKE_MODULE_LINKER_FLAGS_RELEASE \"-fsanitize=address\" CACHE STRING \"\")",
        ] {
            assert!(text.contains(&format!("{line}\n")), "missing `{line}` in\n{text}");
        }
    }

    #[test]
    fn c_standard_goes_into_the_c_flags_and_no_cxx_standard_leaves_cmake_to_choose() {
        let toolchain = Toolchain {
            cxx: Driver::new("/tc/g++".into()),
            cc: Driver::new("/tc/gcc".into()),
            ar: "/tc/ar".into(),
            id: CompilerId { vendor: Vendor::Gcc, version: [13, 2, 0] },
            target: Triple::new("x86_64-pc-linux-gnu".to_owned()),
            cxx_std: None,
            cxx_std_gnu: None,
            c_stds: Default::default(),
        };
        let gnu99 = StdFlag { flag: "-std=gnu99".to_owned(), complete: true };
        let exported = ["-DZ".to_owned()];
        let text = ToolchainFile {
            toolchain: &toolchain,
            cxx_std: None,
            cxx_gnu: false,
            c_std_flag: Some(&gnu99),
            flags: &[],
            link_flags: &[],
            exported_flags: &exported,
            exported_link_flags: &[],
            prefix_path: &[],
        }
        .render();
        assert!(
            text.contains("set(CMAKE_C_FLAGS \"-std=gnu99 -DZ\" CACHE STRING \"\")\n"),
            "{text}"
        );
        assert!(text.contains("set(CMAKE_CXX_FLAGS \"-DZ\" CACHE STRING \"\")\n"), "{text}");
        assert!(!text.contains("CMAKE_CXX_STANDARD"), "{text}");
    }

    #[test]
    fn gnu_dialect_turns_on_the_extensions_and_passes_the_gnu_flag() {
        let toolchain = Toolchain {
            cxx: Driver::new("/tc/g++".into()),
            cc: Driver::new("/tc/gcc".into()),
            ar: "/tc/ar".into(),
            id: CompilerId { vendor: Vendor::Gcc, version: [13, 2, 0] },
            target: Triple::new("x86_64-pc-linux-gnu".to_owned()),
            cxx_std: Some(StdFlag { flag: "-std=c++20".to_owned(), complete: true }),
            cxx_std_gnu: Some(StdFlag { flag: "-std=gnu++20".to_owned(), complete: true }),
            c_stds: Default::default(),
        };
        let file = |cxx_gnu| {
            ToolchainFile {
                toolchain: &toolchain,
                cxx_std: Some(CxxStd::Cxx20),
                cxx_gnu,
                c_std_flag: None,
                flags: &[],
                link_flags: &[],
                exported_flags: &[],
                exported_link_flags: &[],
                prefix_path: &[],
            }
            .render()
        };
        let (strict, gnu) = (file(false), file(true));
        assert!(strict.contains("set(CMAKE_CXX_EXTENSIONS OFF)\n"), "{strict}");
        assert!(strict.contains("set(CMAKE_CXX_FLAGS \"-std=c++20\" CACHE STRING \"\")\n"));
        assert!(gnu.contains("set(CMAKE_CXX_EXTENSIONS ON)\n"), "{gnu}");
        assert!(gnu.contains("set(CMAKE_CXX_FLAGS \"-std=gnu++20\" CACHE STRING \"\")\n"));
        assert!(gnu.contains("set(CMAKE_CXX_STANDARD 20)\n"));
    }

    #[test]
    fn imported_package_is_a_static_or_an_interface_target() {
        let package = ImportedPackage {
            name: "zlib",
            library: Some(Path::new("/out/lib/libzlib.a")),
            include_dirs: &["/src/zlib/include".into()],
            defines: &["ZLIB_CONST".to_owned()],
            links: &["/out/lib/libbase.a".to_owned(), "-pthread".to_owned()],
        };
        assert_eq!(
            package.render(),
            "# Written by fracht. Changes are overwritten.\n\
             if(NOT TARGET zlib::zlib)\n  \
             add_library(zlib::zlib STATIC IMPORTED)\n  \
             set_target_properties(zlib::zlib PROPERTIES\n    \
             IMPORTED_LOCATION \"/out/lib/libzlib.a\"\n    \
             INTERFACE_INCLUDE_DIRECTORIES \"/src/zlib/include\"\n    \
             INTERFACE_COMPILE_DEFINITIONS \"ZLIB_CONST\"\n    \
             INTERFACE_LINK_LIBRARIES \"/out/lib/libbase.a;-pthread\")\n\
             endif()\n\
             set(zlib_INCLUDE_DIRS \"/src/zlib/include\")\n\
             set(zlib_LIBRARIES zlib::zlib)\n"
        );

        let headers_only = ImportedPackage { library: None, defines: &[], links: &[], ..package };
        let text = headers_only.render();
        assert!(text.contains("add_library(zlib::zlib INTERFACE IMPORTED)"), "{text}");
        assert!(!text.contains("IMPORTED_LOCATION") && !text.contains("LINK_LIBRARIES"), "{text}");
        assert_eq!(
            ImportedPackage::path_below(Path::new("/p"), "zlib"),
            Path::new("/p/lib/cmake/zlib/zlib-config.cmake")
        );
    }

    #[test]
    fn quoting_escapes_what_cmake_would_interpret() {
        assert_eq!(quoted(r#"C:\dir "x" ${y}"#), r#""C:\\dir \"x\" \${y}""#);
    }

    #[test]
    fn versions_are_parsed_and_compared_by_number() {
        let minimum = |text: &str| CMakeVersion::try_from(text.to_owned());
        let found = |text: &str| Version::parse(text).unwrap();
        assert!(minimum("3.8").unwrap().is_met_by(&found("3.28.1")));
        assert!(minimum("3.8.0").unwrap().is_met_by(&found("3.8.0")));
        assert!(minimum("3").unwrap().is_met_by(&found("3.0.0")));
        assert!(!minimum("3.0").unwrap().is_met_by(&found("2.8.12")));
        assert!(!minimum("3.28.2").unwrap().is_met_by(&found("3.28.1")));
        assert_eq!(minimum("3.10").unwrap().to_string(), "3.10");
        for wrong in ["", "3.x", "3..1", "v3.10", "3.10.1.2", "3.10-rc1", " 3.10", "+3"] {
            let error = minimum(wrong).unwrap_err();
            assert!(error.starts_with(&format!("`{wrong}` is not a CMake version")), "{error}");
        }
    }
}
