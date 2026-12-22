# Copr's "make srpm" method runs this, as root in a Fedora chroot with network
# access, to get the source RPM it then builds without network. See "Copr" in
# CONTRIBUTING.md.
#
#   make -f .copr/Makefile srpm outdir=/some/folder

root := $(dir $(abspath $(lastword $(MAKEFILE_LIST))))..

# The checkout belongs to another user there, which git otherwise refuses.
export GIT_CONFIG_COUNT := 1
export GIT_CONFIG_KEY_0 := safe.directory
export GIT_CONFIG_VALUE_0 := *

.PHONY: srpm
srpm:
	dnf install -y --setopt=install_weak_deps=False git-core rpm-build cargo rust
	rm -rf "$(root)/target/rpm/SRPMS"
	"$(root)/packaging/rpm/build.sh" --srpm
	mkdir -p "$(outdir)"
	cp "$(root)"/target/rpm/SRPMS/*.src.rpm "$(outdir)"
