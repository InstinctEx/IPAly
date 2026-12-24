#!/bin/bash
# Generate a cask from an already notarized archive. Print to stdout for review.
set -euo pipefail
cd "$(dirname "$0")/.."
base=${1:?Supply the HTTPS release directory}
[[ "$base" =~ ^https://[a-zA-Z0-9._/-]+$ ]] || exit 2
version=$(plutil -extract CFBundleShortVersionString raw desktop/Info.plist)
arch=$(uname -m)
case "$arch" in
    arm64) cpu=arm ;;
    x86_64) cpu=intel ;;
    *) exit 2 ;;
esac
name="IPAly-$version-$arch.zip"
cd "${CARGO_TARGET_DIR:-target}/release"
shasum -a 256 -c "$name.sha256" >&2
sha=$(shasum -a 256 "$name" | cut -d ' ' -f1)
cat <<RUBY
cask "ipaly" do
  version "$version"
  sha256 "$sha"

  url "${base%/}/IPAly-#{version}-$arch.zip"
  name "IPAly"
  desc "Inspect, sign and install iOS development apps"
  homepage "${base%/}/"

  depends_on arch: :$cpu
  depends_on macos: ">= :sonoma"
  depends_on formula: "libimobiledevice"
  depends_on formula: "ideviceinstaller"

  app "IPAly.app"

  uninstall launchctl: "local.sideloader.ipa-inspect.refresh",
            quit: "local.sideloader.ipa-inspect",
            delete: "~/Library/LaunchAgents/local.sideloader.ipa-inspect.refresh.plist"

  zap trash: "~/Library/Application Support/IPA Inspect"
end
RUBY
