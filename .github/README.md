# Ympactor

[![GitHub Release](https://img.shields.io/github/v/release/DevYatsu/ympactor?include_prereleases)](https://github.com/DevYatsu/ympactor/releases)
[![GitHub Downloads (all assets, all releases)](https://img.shields.io/github/downloads/DevYatsu/ympactor/total)](https://github.com/DevYatsu/ympactor/releases)
[![GitHub License](https://img.shields.io/github/license/DevYatsu/ympactor?color=%23F26A2E)](https://github.com/DevYatsu/ympactor/blob/main/LICENSE)

Ympactor is an open-source, cross-platform, and feature rich iOS sideloading application. Supporting macOS, Linux[^1], and Windows[^2].

[^1]: On Linux, usbmuxd must be installed on your system. Don't worry though, it comes with most popular distributions by default already! However, due to some distributions [udev](https://man7.org/linux/man-pages/man7/udev.7.html) rules `usbmuxd` may stop running after no devices are connected causing Ympactor to not detect the device after plugging it in. You can mitigate this by plugging your phone first then restarting the app. \
\
Auto-refresh will not work the same as it would on other platforms like macOS/Windows, due to `usbmuxd` lacking WiFi connectivity so it will attempt to do it automatically only when a device is plugged in, we are looking for a proper solution though.\
\
Some distributions (like Bazzite) may need you to run `sudo update-crypto-policies` so `usbmuxd` ends up detecting the device again.

[^2]: On Windows, [iTunes](https://support.apple.com/en-us/106372) must be downloaded so Ympactor is able to use the drivers for interacting with Apple devices.

## Screenshots

![The welcome screen: apps fly from Ympactor to an iPhone](screenshots/welcome.png)

A free Apple ID is enough. Pick an app, sign it as yours, and Ympactor keeps it running.

| Watch every step | Forget the 7-day limit |
|------------------|------------------------|
| ![An app being sent to an iPhone](screenshots/install.png) | ![My Apps, with the time each app has left](screenshots/my-apps.png) |
| Drop in an `.ipa`, over USB or Wi-Fi. You can keep using Ympactor while it installs. | See how long each app has left. Ympactor re-signs them in the background before they expire. |

| Browse app sources | Make it yours |
|--------------------|---------------|
| ![The apps of a source, ready to install](screenshots/sources.png) | ![The options of an app before it is installed](screenshots/options.png) |
| Add an AltStore-style source and install its apps in one click, or paste a direct link. | Change the name, icon and version, add tweaks, or turn on file sharing and 120 Hz. |

<sub>The apps, source and account shown are made up.</sub>

## About this fork

This is a fork of [Impactor](https://github.com/claration/Impactor) by CLARATION. The original repository was archived, and I kept running into issues with it, so I forked it to fix them. I also add the features I need and the ones I think are useful.

### Fixes

- Signing in no longer fails with `HTTP 503` from `gsa.apple.com/grandslam/GsService2`. Apple refuses the Mac identity the Anisette server reports, so Ympactor now presents one Apple accepts ([upstream issue #305](https://github.com/claration/Impactor/issues/305)).
- You get a single SMS code at sign-in. Ympactor reuses the code Apple already sent instead of asking for a second one, and a wrong code asks you to try again instead of sending you back to the password step.
- Apps whose Apple account was removed no longer fail to refresh every few minutes. Their refresh entries are cleaned up.

### Added

- An onboarding flow that requires an Apple account before anything else, with sign-in inside the main window instead of a separate login window.
- A troubleshooting card when sign-in fails. It explains the likely cause and lists steps to try, with links to [Apple's System Status](https://www.apple.com/support/systemstatus/) page and a button to reset Anisette data.
- Errors you can select and copy like text in a browser.
- An Inter body font, with monospace kept for device and bundle IDs.
- Every new and reworded string translated into all 15 supported languages.
- A full UI redesign: a larger window, a sidebar layout and consistent components, so screens scroll instead of clipping.
- Automatic background re-signing before the 7-day certificate expires:
  - On by default.
  - Retries that wait longer after each failure and don't spam notifications.
  - A warning when an app is about to expire and its device isn't connected.
  - A refresh as soon as the device connects.
- A My Apps screen with app icons, each app's status, expiry, next refresh, last error, and Refresh now / Pause / Remove buttons.
- A prompt to launch Ympactor at login, since background refresh only runs while it's open.
- A warning about the 3-app limit on free accounts.
- Keyboard shortcuts: Cmd/Ctrl+1..4 to switch screens, Cmd/Ctrl+O to open an IPA file.
- Installs keep running in the background while you navigate the app.
- Sensitive data (Apple ID email, device UDID, team ID) is masked until clicked.
- Double-click the top of the window to maximize (macOS).

### Features

- User friendly and clean UI.
- Supports installing [SideStore](https://github.com/SideStore/SideStore) and [LiveContainer](https://github.com/LiveContainer/LiveContainer) properly.
- Supports Linux.
- Sign and sideload applications on iOS 9.0+ & Mac with your Apple ID.
  - Installing with [AppSync](https://github.com/akemin-dayo/AppSync) is supported.
  - Installing with ipatool gotten ipa's is supported.
    - Automatically disables updates from the App Store.
- Simple customization options for the app.
- Tweak support for advanced users, using [ElleKit](https://github.com/tealbathingsuit/ellekit) for injection.
  - Supports injecting `.deb` and `.dylib` files.
  - Supports adding `.framework`, `.bundle`, and `.appex` directories.
  - Supports replacing Cydia Substrate with ElleKit for 26.0 compatibility.
- Generates P12 for SideStore/AltStore to use, similar to Altserver.
- Automatically populate pairing files for apps like SideStore, Antrag, and Protokolle.
- Comes with simple device utilities for retrusting/placing pairing file.
- Export P12 for use with LiveContainer.
- Almost *proper* entitlement handling and can register app plugins.
  - Able to request entitlements like `increased-memory-limit`, for emulators like MelonX or UTM.

## Download

The only supported way to install Ympactor is from the [GitHub Releases page](https://github.com/DevYatsu/ympactor/releases). Download the asset for your OS and open it:

- **macOS:** download the .dmg asset, open it, and drag Ympactor into Applications. If macOS blocks it the first time, open System Settings › Privacy & Security and choose Open Anyway.
- **Linux:** download the .AppImage asset for your architecture and run it.
- **Windows:** download the `-setup.exe` asset for your architecture and run it. It can add a desktop shortcut, put `plumesign` on the PATH, and open `.ipa` files with Ympactor. For a silent install, run it with `/S`, and optionally `/DESKTOP=0`, `/PATH=1`, `/IPA=1` and, last, `/D=C:\folder`.

Ympactor looks for a new version when it starts and once a day, and downloads it in the background. Choose **Restart and update** in Settings › About, or in the tray menu, to install it. Copies built from source only link to the new version.

## How it works

How it works is that we try to replicate what [Xcode](https://developer.apple.com/xcode/) would do but in our own application, by using your Apple Account (which serves the purpose of being a "Developer") so we can request certificates, provisioning profiles, and register your device from Apple themselves. 

Apple here is the provider of these and how we'll even be able to get apps on your phone. Unfortunately, without paying for their developer program you are limited to 7-days and a limited amount of apps/components you can register.

The very first thing we do when trying to sideload an app, is register your idevice to their servers, then try to create a certificate. These last 365 days, we also store the key locally so you would need to copy these keys over to other machines, if you don't, Ympactor will try to make a new one.

After that, we try to register your app that you're trying to sideload, and try to provision it with proper entitlements gathered from the binary. Once we do, we have to download the neccessary files when signing, that being the certificate and provisioning profile that we just created.

Lastly, we do all of the necessary modifications we need to the app you're trying to sideload, can range between tweaks, name changing, etc. Though most importantly, we need to *sign* the app using [apple-codesign-rs](https://github.com/indygreg/apple-platform-rs) so we can **install it** with [idevice](https://github.com/jkcoxson/idevice)!

That's the entire gist of how this works! Of course its very short and brief, however feel free to look how it works since it is open source.

### Pairing File

Ympactor also allows the user to generate a pairing file for applications to talk directly to the device remotely. This pairing file is device specific and will become invalid if you ever re-trust/update/reset.

Supported apps for pairing file:
- [`SideStore`](https://github.com/SideStore/SideStore): Uses your Apple ID to install iOS apps.
- [`Feather`](https://github.com/khcrysalis/Feather): Uses raw certificates to install iOS apps.
- [`SparseBox`](https://github.com/khanhduytran0/SparseBox): Device customizer.
- [`LiveContainer + SideStore`](https://github.com/LiveContainer/LiveContainer) Uses your Apple ID to install iOS apps.
- [`Antrag`](https://github.com/khcrysalis/Antrag): List currently installed iOS apps.
- [`Protokolle`](https://github.com/khcrysalis/Protokolle): View logs from system processes.
- [`StikDebug`](https://github.com/StephenDev0/StikDebug): Enable JIT for iOS apps.
- [`EnsWilde`](https://github.com/YangJiiii/EnsWilde): Device customizer.
- [`ByeTunes`](https://github.com/EduAlexxis/ByeTunes): Import mp3 files to the Music App.
- [`Reynard Browser`](https://github.com/minh-ton/reynard-browser): An experimental Gecko-based web browser for iOS 14+.
- [`Ksign`](https://github.com/Nyasami/Ksign): Uses raw certificates to install iOS apps.

You can retrieve this file by either sideloading the supported app of your choice, or going to the `Utilities` page when a device is connected and press install for the supported app.

## Translating

Ympactor now has translation support, all localizations are located in `locales/<lang>.toml`.

To add a new language, copy `en.toml` to `<language_code>.toml` so all the strings are copied appropriately, and start translating!

To properly contribute and test potentially test localizations, you can head over to the [contributing guide](./CONTRIBUTING.md).

## Acknowledgements

- [CLARATION](https://github.com/claration) - The maker of the original Impactor.
- [Paige](https://github.com/ssalggnikool) - Icon & packaging.
- [SideStore](https://github.com/SideStore/apple-private-apis) - Grandslam auth & Omnisette.
- [gms.py](https://gist.github.com/JJTech0130/049716196f5f1751b8944d93e73d3452) - Grandslam auth API references.
- [isideload](https://github.com/nab138/isideload) - Code for properly grabbing Xcode token.
- [Sideloader](https://github.com/Dadoum/Sideloader) - Apple Developer API references.
- [PyDunk](https://github.com/nythepegasus/PyDunk) - `v1` Apple Developer API references.
- [idevice](https://github.com/jkcoxson/idevice) - Used for communication with `installd`, specifically for sideloading the apps to your devices.
- [apple-codesign-rs](https://github.com/indygreg/apple-platform-rs) - Codesign alternative, modified and extended upon to work for Ympactor.

<a href="https://github.com/iced-rs/iced">
  <img src="https://gist.githubusercontent.com/hecrj/ad7ecd38f6e47ff3688a38c79fd108f0/raw/74384875ecbad02ae2a926425e9bcafd0695bade/color.svg" width="130px">
</a>

## License

Project is licensed under the MIT license. You can see the full details of the license [here](https://github.com/DevYatsu/ympactor/blob/main/LICENSE). Some components may be licensed under different licenses, see their respective directories for details.
