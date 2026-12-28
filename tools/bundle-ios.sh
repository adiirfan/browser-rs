#!/usr/bin/env bash
set -euo pipefail

kind="${1:-device}"
id="${BUNDLE_ID:-com.hollocollab.browser}"
min="${IOS_MIN:-16.0}"

case "$kind" in
  device)
    triple="aarch64-apple-ios"
    sdk_platform="iphoneos"
    platform="iPhoneOS"
    ;;
  sim)
    triple="aarch64-apple-ios-sim"
    sdk_platform="iphonesimulator"
    platform="iPhoneSimulator"
    ;;
  *)
    echo "usage: $0 [device|sim]" >&2
    exit 2
    ;;
esac

root="$(cd "$(dirname "$0")/.." && pwd)"
export PATH="$HOME/.cargo/bin:$PATH"
export IPHONEOS_DEPLOYMENT_TARGET="$min"

(cd "$root" && cargo build --release -p browser-ios --target "$triple")

app="$root/target/ios/$kind/HoloBrowser.app"
rm -rf "$app"
mkdir -p "$app/assets" "$app/fonts"

cp "$root/target/$triple/release/HoloBrowser" "$app/HoloBrowser"
cp "$root/app/src/main/assets/picker.js" "$app/assets/picker.js"
cp "$root/app/src/main/assets/video.js" "$app/assets/video.js"
cp "$root/app/src/main/assets/licenses.html" "$app/assets/licenses.html"

# Precompiled adblock engine + WKContentRuleList JSON chunks
for f in "$root"/ios/prebuilt/adblock_engine.dat "$root"/ios/prebuilt/adblock_cb_*.json; do
  [ -f "$f" ] && cp "$f" "$app/"
done

# Bundle Roboto + CJK fallback fonts for Dark Holo renderer
fonts_src="${IOS_FONTS:-$HOME/ios-holo-fonts}"
if [ -d "$fonts_src" ]; then
  cp "$fonts_src"/*.ttf "$fonts_src"/*.otf "$app/fonts/" 2>/dev/null || true
fi

# Compile AppIcon asset catalog
if xcrun --find actool >/dev/null 2>&1 && [ -d "$root/ios/Assets.xcassets" ]; then
  xcrun actool "$root/ios/Assets.xcassets" \
    --compile "$app" \
    --platform "$sdk_platform" \
    --minimum-deployment-target "$min" \
    --app-icon AppIcon \
    --output-partial-info-plist "$app/.icon-partial.plist" >/dev/null
  rm -f "$app/.icon-partial.plist"
fi

cat > "$app/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>HoloBrowser</string>
<key>CFBundleIdentifier</key><string>$id</string>
<key>CFBundleName</key><string>Holo Browser</string>
<key>CFBundleDisplayName</key><string>Holo Browser</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>2.1.8</string>
<key>CFBundleVersion</key><string>2</string>
<key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
<key>CFBundleIcons</key><dict><key>CFBundlePrimaryIcon</key><dict><key>CFBundleIconFiles</key><array><string>AppIcon60x60</string></array><key>CFBundleIconName</key><string>AppIcon</string></dict></dict>
<key>CFBundleIcons~ipad</key><dict><key>CFBundlePrimaryIcon</key><dict><key>CFBundleIconFiles</key><array><string>AppIcon60x60</string><string>AppIcon76x76</string></array><key>CFBundleIconName</key><string>AppIcon</string></dict></dict>
<key>CFBundleSupportedPlatforms</key><array><string>$platform</string></array>
<key>MinimumOSVersion</key><string>$min</string>
<key>UIDeviceFamily</key><array><integer>1</integer><integer>2</integer></array>
<key>UIRequiredDeviceCapabilities</key><array><string>arm64</string><string>metal</string></array>
<key>UILaunchScreen</key><dict/>
<key>UISupportedInterfaceOrientations</key><array>
  <string>UIInterfaceOrientationPortrait</string>
  <string>UIInterfaceOrientationLandscapeLeft</string>
  <string>UIInterfaceOrientationLandscapeRight</string>
</array>
<key>UIStatusBarStyle</key><string>UIStatusBarStyleLightContent</string>
<key>UIViewControllerBasedStatusBarAppearance</key><true/>
<key>CADisableMinimumFrameDurationOnPhone</key><true/>
<key>UIFileSharingEnabled</key><true/>
<key>LSSupportsOpeningDocumentsInPlace</key><true/>
<key>UIBackgroundModes</key><array><string>audio</string></array>
<key>NSAppTransportSecurity</key><dict><key>NSAllowsArbitraryLoads</key><true/><key>NSAllowsArbitraryLoadsForMedia</key><true/></dict>
<key>UIApplicationSceneManifest</key><dict>
  <key>UIApplicationSupportsMultipleScenes</key><false/>
  <key>UISceneConfigurations</key><dict>
    <key>UIWindowSceneSessionRoleApplication</key><array><dict>
      <key>UISceneConfigurationName</key><string>Default</string>
      <key>UISceneDelegateClassName</key><string>HBSceneDelegate</string>
    </dict></array>
  </dict>
</dict>
</dict></plist>
PLIST

echo "Bundled: $app"
ls -lh "$app"
