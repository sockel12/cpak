# GCC 4.4.7 on 32-bit CentOS 6: the oldest compiler fracht supports, for
# checking that C++98 code really builds with it. Build with
# `--platform linux/386`.

# CentOS 6 is end of life and its packages live in the vault. They are fetched
# here and not by yum, because the old userland cannot be relied on to reach
# the network: on GitHub's runners it does not resolve host names.
FROM --platform=$BUILDPLATFORM alpine:3 AS packages
WORKDIR /rpms
COPY docker/centos6-gcc.sha256 /
RUN while read -r _ path; do \
      mkdir -p "$(dirname "$path")" \
      && wget -q -O "$path" "https://vault.centos.org/6.10/$path" || exit 1; \
    done < /centos6-gcc.sha256 \
 && sha256sum -c /centos6-gcc.sha256

FROM i386/centos:6
COPY --from=packages /rpms /rpms
RUN rpm -U /rpms/*/i386/Packages/*.rpm && rm -r /rpms
