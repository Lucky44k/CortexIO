# Packages the binary built by .github/workflows/release.yml from the checkout given as _sourcedir.
%global debug_package %{nil}

Name:           cortexio
Version:        0.1.0
Release:        1%{?dist}
Summary:        Linux-native file manager for local folders, archives and network shares
License:        GPL-3.0-only
URL:            https://github.com/Lucky44k/CortexIO
ExclusiveArch:  x86_64
# Library dependencies are found automatically; these are loaded at run time.
Requires:       qt6-qtsvg
Requires:       qt6-qtwayland
Requires:       hicolor-icon-theme
Recommends:     breeze-icon-theme
Recommends:     libsecret
Recommends:     udisks2

%description
CortexIO browses local folders, ZIP, 7Z and TAR archives and SFTP, FTP(S), SMB and
WebDAV connections in one tabbed Qt Quick window, with resumable transfers, offline
folders and thumbnails shared with other desktop file managers.

%install
install -Dm755 %{_sourcedir}/target/release/cortexio %{buildroot}%{_bindir}/cortexio
install -Dm644 %{_sourcedir}/packaging/cortexio.desktop %{buildroot}%{_datadir}/applications/cortexio.desktop
install -Dm644 %{_sourcedir}/packaging/cortexio.svg %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/cortexio.svg
install -Dm644 %{_sourcedir}/LICENSE %{buildroot}%{_datadir}/licenses/%{name}/LICENSE

%files
%{_bindir}/cortexio
%{_datadir}/applications/cortexio.desktop
%{_datadir}/icons/hicolor/scalable/apps/cortexio.svg
%{_datadir}/licenses/%{name}/LICENSE
