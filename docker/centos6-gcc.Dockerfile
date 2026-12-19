# GCC 4.4.7 on 32-bit CentOS 6: the oldest compiler fracht supports, for
# checking that C++98 code really builds with it.
FROM --platform=linux/386 i386/centos:6

# CentOS 6 is end of life: the mirror list is gone and the packages live in
# the vault. Packages are still checked against the key shipped in the image.
RUN rm /etc/yum.repos.d/*.repo \
 && printf '%s\n' \
      '[base]' \
      'name=CentOS 6.10 - Base (vault)' \
      'baseurl=https://vault.centos.org/6.10/os/i386/' \
      'gpgcheck=1' \
      'gpgkey=file:///etc/pki/rpm-gpg/RPM-GPG-KEY-CentOS-6' \
      '' \
      '[updates]' \
      'name=CentOS 6.10 - Updates (vault)' \
      'baseurl=https://vault.centos.org/6.10/updates/i386/' \
      'gpgcheck=1' \
      'gpgkey=file:///etc/pki/rpm-gpg/RPM-GPG-KEY-CentOS-6' \
      > /etc/yum.repos.d/vault.repo \
 && yum install -y gcc-c++ make binutils \
 && yum clean all
