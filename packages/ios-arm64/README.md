# @solidrt/ios-arm64

SolidRT platform package for iOS arm64 devices. iOS is a preview: `sol` does not use this package yet.

It holds the player executable, `solidrt-go`, and ANGLE on Metal, `libEGL.framework` and `libGLESv2.framework`, built for a device (aarch64-apple-ios). None of them is signed. An app bundle puts the executable at its root and the two frameworks in its `Frameworks/` folder.
