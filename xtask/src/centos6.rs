//! Runs the i686 binaries in a CentOS 6 container. That covers the old
//! userland only: a container uses the Docker host's kernel, which is why
//! `kernel-smoke` exists.

use std::process::Command;

use crate::shell::{self, Result};
use crate::{dist, docker};

const IMAGE: &str =
    "i386/centos:6@sha256:498c1320b2574fc5bbf897768ffd2c510edf0af3bc4c561aa1836f64845c1c27";
const PLATFORM: &str = "linux/386";

const SCRIPT: &str = r#"set -e
cat /etc/redhat-release
/fracht/fracht self-test
for test in /fracht/tests/*; do "$test"; done"#;

/// The tests run again with the distribution's GCC 4.4.7, which the tests of
/// the real compiler must find. A new project has to build and pass its tests
/// with it, both as C++98 and in the compiler's draft of C++11, and the
/// warning of an unused variable is shown as JSON.
const GCC_SCRIPT: &str = r#"set -e
g++ --version | head -n 1
failed=
for test in /fracht/tests/*; do FRACHT_TEST_REQUIRE=cxx,env,sh,linux "$test" || failed="$failed ${test##*/}"; done
test -z "$failed" || { echo "failed with GCC 4.4.7:$failed"; exit 1; }
export HOME=/tmp/home
mkdir -p /tmp/work
cd /tmp/work
/fracht/fracht new first
cd first
/fracht/fracht test
/fracht/fracht run
printf 'int main() {\n    int unused;\n    return 0;\n}\n' > src/main.cpp
/fracht/fracht build --message-format json
cd ..
/fracht/fracht new draft --cxx-std 11
cd draft
sed -i 's/^googletest = .*/googletest = "~1.8"/' Fracht.toml
grep -q '^googletest = "~1.8"$' Fracht.toml
/fracht/fracht test"#;

pub fn run() -> Result<()> {
    let binaries = dist::built_baseline()?;
    docker::require()?;
    let in_container = |image: &str, script: &str| {
        shell::run(
            Command::new("docker")
                .args(["run", "--rm", "--platform", PLATFORM, "--volume"])
                .arg(docker::mount(&binaries, "/fracht:ro"))
                .args(["--env", "FRACHT_TEST_BIN_DIR=/fracht", image, "sh", "-c", script]),
        )
    };
    in_container(IMAGE, SCRIPT)?;
    in_container(&docker::build_image_for("centos6-gcc", PLATFORM)?, GCC_SCRIPT)
}
