#!/usr/bin/env bash
# Writes a stub macOS SDK to $1, so that Linux can link the macOS binary.
#
# Apple licenses its SDK for use on Macs only. The linker just needs to know
# which framework exports which symbol, so the names are enough. Zig and
# cargo-zigbuild bring the rest: libSystem, libc++ and libiconv.
#
# If the link fails with "undefined symbol: _CF...", "_Sec..." or "_SC...", a
# dependency calls something new. Add the name to its framework below.
set -euo pipefail

sdk=${1:?usage: macos-sdk.sh <directory>}
mkdir -p "$sdk/usr/lib"

stub() {
  local file=$1 install=$2 version=$3 symbols=''
  shift 3
  if (( $# )); then symbols=$(printf ', _%s' "$@"); fi
  cat > "$file" <<EOF
--- !tapi-tbd
tbd-version: 4
targets: [ arm64-macos ]
install-name: '$install'
current-version: $version
compatibility-version: $version
exports:
  - targets: [ arm64-macos ]
    symbols: [ ${symbols:2} ]
...
EOF
}

framework() {
  local name=$1 path="/System/Library/Frameworks/$1.framework" major=A
  case $name in AppKit|Foundation) major=C ;; esac
  mkdir -p "$sdk$path"
  shift
  stub "$sdk$path/$name.tbd" "$path/Versions/$major/$name" "$@"
}

framework CoreFoundation 150 \
  CFAbsoluteTimeGetCurrent CFLocaleCopyPreferredLanguages \
  CFRunLoopAddObserver CFRunLoopAddSource CFRunLoopAddTimer CFRunLoopGetMain \
  CFRunLoopObserverCreate CFRunLoopSourceCreate CFRunLoopSourceSignal \
  CFRunLoopTimerCreate CFRunLoopTimerSetNextFireDate CFRunLoopWakeUp kCFRunLoopCommonModes \
  CFArrayCreate CFArrayGetCount CFArrayGetValueAtIndex \
  CFDataCreate CFDataGetBytePtr CFDataGetLength CFDateCreate \
  CFDictionaryCreate CFDictionaryGetValueIfPresent CFEqual \
  CFErrorCopyDescription CFErrorCreate CFErrorGetCode \
  CFGetTypeID CFNumberGetTypeID CFNumberGetValue CFRelease CFRetain \
  CFStringCreateWithBytes CFStringCreateWithBytesNoCopy CFStringGetBytes \
  CFStringGetCStringPtr CFStringGetLength CFStringGetTypeID \
  kCFAbsoluteTimeIntervalSince1970 kCFAllocatorDefault kCFAllocatorNull \
  kCFBooleanFalse kCFBooleanTrue kCFErrorDomainOSStatus \
  kCFTypeArrayCallBacks kCFTypeDictionaryKeyCallBacks \
  kCFTypeDictionaryValueCallBacks

framework Security 1 \
  SecCertificateCopyData SecCertificateCopySubjectSummary \
  SecCertificateCreateWithData SecCopyErrorMessageString \
  SecPolicyCreateSSL SecTrustCreateWithCertificates SecTrustEvaluate \
  SecTrustSetAnchorCertificates SecTrustSetAnchorCertificatesOnly \
  SecTrustSetOCSPResponse SecTrustSetVerifyDate \
  SecTrustSettingsCopyCertificates SecTrustSettingsCopyTrustSettings

framework SystemConfiguration 1 \
  SCDynamicStoreCopyProxies SCDynamicStoreCreateWithOptions \
  kSCDynamicStoreUseSessionKeys \
  kSCPropNetProxiesHTTPEnable kSCPropNetProxiesHTTPPort \
  kSCPropNetProxiesHTTPProxy kSCPropNetProxiesHTTPSEnable \
  kSCPropNetProxiesHTTPSPort kSCPropNetProxiesHTTPSProxy

# The shell resolves Objective-C classes at runtime. Even frameworks with no
# directly imported symbols must be loaded, with the same ABI as on a Mac.
framework AppKit 45 \
  NSAboutPanelOptionApplicationIcon NSAboutPanelOptionApplicationName \
  NSAboutPanelOptionApplicationVersion NSAboutPanelOptionCredits \
  NSAboutPanelOptionVersion NSAppKitVersionNumber NSFilenamesPboardType \
  NSImageName{AddTemplate,Advanced,BluetoothTemplate,BookmarksTemplate,Caution} \
  NSImageName{ColorPanel,ColumnViewTemplate,Computer,EnterFullScreenTemplate} \
  NSImageName{Everyone,ExitFullScreenTemplate,FlowViewTemplate,Folder} \
  NSImageName{FolderBurnable,FolderSmart,FollowLinkFreestandingTemplate,FontPanel} \
  NSImageName{GoLeftTemplate,GoRightTemplate,HomeTemplate,IChatTheaterTemplate} \
  NSImageName{IconViewTemplate,Info,InvalidDataFreestandingTemplate} \
  NSImageName{LeftFacingTriangleTemplate,ListViewTemplate,LockLockedTemplate} \
  NSImageName{LockUnlockedTemplate,MenuMixedStateTemplate,MenuOnStateTemplate} \
  NSImageName{MobileMe,MultipleDocuments,Network,PathTemplate,PreferencesGeneral} \
  NSImageName{QuickLookTemplate,RefreshFreestandingTemplate,RefreshTemplate} \
  NSImageName{RemoveTemplate,RevealFreestandingTemplate} \
  NSImageName{RightFacingTriangleTemplate,ShareTemplate,SlideshowTemplate} \
  NSImageName{SmartBadgeTemplate,StatusAvailable,StatusNone} \
  NSImageName{StatusPartiallyAvailable,StatusUnavailable} \
  NSImageName{StopProgressFreestandingTemplate,StopProgressTemplate,TrashEmpty} \
  NSImageName{TrashFull,User,UserAccounts,UserGroup,UserGuest}
framework Foundation 300 NSUserActivityTypeBrowsingWeb
framework ApplicationServices 1 TransformProcessType
framework Carbon 2 LMGetKbdType TISCopyCurrentKeyboardLayoutInputSource \
  TISGetInputSourceProperty kTISPropertyUnicodeKeyLayoutData
framework ColorSync 1 CGDisplayCreateUUIDFromDisplayID
framework CoreGraphics 64 \
  CGAcquireDisplayFadeReservation CGDisplayBounds CGDisplayCapture CGDisplayFade \
  CGDisplayModeRelease CGDisplayModeRetain CGDisplayPixelsHigh CGDisplayPixelsWide \
  CGDisplayRelease CGDisplaySetDisplayMode CGGetActiveDisplayList CGMainDisplayID \
  CGReleaseDisplayFadeReservation CGRestorePermanentDisplayConfiguration CGShieldingWindowLevel
framework CoreServices 1 UCKeyTranslate
framework CoreVideo 1.2
framework ServiceManagement 1
framework UniformTypeIdentifiers 1
framework WebKit 1

stub "$sdk/usr/lib/libobjc.tbd" /usr/lib/libobjc.A.dylib 1 \
  OBJC_EHTYPE_id __objc_personality_v0 \
  class_addIvar class_addMethod class_addProtocol class_getInstanceVariable \
  class_getName class_isMetaClass ivar_getOffset object_getClass \
  objc_alloc objc_allocateClassPair objc_autoreleasePoolPop objc_autoreleasePoolPush \
  objc_autoreleaseReturnValue objc_begin_catch objc_destroyWeak objc_end_catch \
  objc_getClass objc_getProtocol objc_initWeak objc_loadWeakRetained objc_msgSend \
  objc_msgSendSuper objc_registerClassPair objc_release objc_retain \
  objc_retainAutoreleasedReturnValue sel_getName sel_registerName

# aws-lc-sys drops its CPU jitter entropy source when this header is missing,
# although it uses nothing from it.
headers="$sdk/System/Library/Frameworks/CoreServices.framework/Headers"
mkdir -p "$headers"
: > "$headers/CoreServices.h"
