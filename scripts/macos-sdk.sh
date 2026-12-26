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

framework() {
  local name=$1 version=$2
  shift 2
  local path="/System/Library/Frameworks/$name.framework" symbols
  symbols=$(printf ', _%s' "$@")
  mkdir -p "$sdk$path"
  cat > "$sdk$path/$name.tbd" <<EOF
--- !tapi-tbd
tbd-version: 4
targets: [ arm64-macos ]
install-name: '$path/Versions/A/$name'
current-version: $version
compatibility-version: $version
exports:
  - targets: [ arm64-macos ]
    symbols: [ ${symbols:2} ]
...
EOF
}

framework CoreFoundation 150 \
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

# aws-lc-sys drops its CPU jitter entropy source when this header is missing,
# although it uses nothing from it.
headers="$sdk/System/Library/Frameworks/CoreServices.framework/Headers"
mkdir -p "$headers"
: > "$headers/CoreServices.h"
