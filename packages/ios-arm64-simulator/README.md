# @solidrt/ios-arm64-simulator

SolidRT platform package for the iOS simulator on Apple Silicon. iOS is a preview: `sol` does not use this package yet.

It holds the player executable, `solidrt-go`, and ANGLE on Metal, `libEGL.framework` and `libGLESv2.framework`, built for the simulator (aarch64-apple-ios-sim). None of them is signed. An app bundle puts the executable at its root and the two frameworks in its `Frameworks/` folder.
