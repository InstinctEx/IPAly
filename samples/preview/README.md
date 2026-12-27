# Runnable Preview IPA (experimental)

The earlier inspector fixture contains only synthetic plists and cannot launch. This is a tiny unsigned iOS app built from public Objective-C declarations using Command Line Tools, without a full iPhoneOS SDK. Use a fresh build. The original fixture lacked scene delegate protocol declarations and crashed at launch.

```sh
samples/preview/build.sh target/qa/Preview-new.ipa
```

Open the new IPA in IPAly. Select **This Mac**, sign in or provide a compatible Apple development profile. Choose **Start**. Approve new account resources only if prompted. Leave **Open after install** selected to launch the sample. Existing apps are protected. To remove the sample, quit it and move its outer app bundle from `/Applications/iOS` to the Trash. Keep signed output and account material outside Git.

The corrected sample launched on macOS 27.2.1 and displayed “Preview launched successfully.” Finder rejected the earlier signed IPA with error 1147.

Apple documents **My Mac (Designed for iPad)** for testing a compatible iOS app from its Xcode project. It requires full Xcode and was not tested here. A native macOS build of the Preview source would produce a separate app. This sample currently builds only the iOS IPA. For a live iPhone test with persistence and an optional custom library, use [Counter](../counter/README.md). [Apple's Mac development guidance](https://developer.apple.com/videos/play/wwdc2020/10114/)
