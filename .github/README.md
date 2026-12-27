# Ympactor

Ympactor installs apps on your iPhone or iPad from a Mac, Windows or Linux computer. Give it an `.ipa` file, and it signs the app with your Apple ID, sends it over USB or Wi-Fi, and signs it again before it expires. A free Apple ID is enough, and no jailbreak is needed.

![The welcome screen: apps fly from Ympactor to an iPhone](screenshots/welcome.png)

| Watch every step | Forget the 7-day limit |
|------------------|------------------------|
| ![An app being sent to an iPhone](screenshots/install.png) | ![My Apps, with the time each app has left](screenshots/my-apps.png) |

| Browse app sources | Make it yours |
|--------------------|---------------|
| ![The apps of a source, ready to install](screenshots/sources.png) | ![The options of an app before it is installed](screenshots/options.png) |

<sub>The apps, source and account shown are made up.</sub>

## A fork of Impactor

Ympactor is a fork of [Impactor](https://github.com/claration/Impactor) by [claration](https://github.com/claration), started after the project was archived. It does what Impactor does, plus what is listed below. The [original README](https://github.com/claration/Impactor/blob/main/.github/README.md) covers the rest: how signing works, tweaks, pairing files and the apps that use them.

### What I added

**Installing**
- Install from AltStore-style sources or a direct link.
- Pick a file you used recently from the Install page.
- Queue several apps, for several devices.
- Keep using the app during an install, see its real progress and speed, and cancel it if you change your mind.
- Reuse the options you chose last time when you install a new version of an app.
- Remove an app's extensions or its URL schemes.
- Sign with your own certificate instead of your Apple ID, or save your changes to an `.ipa` without signing it.

**Keeping apps alive**
- My Apps shows how long each app has left, and refreshes, pauses, reinstalls or forgets it.
- Failed refreshes are tried again later, and you get a warning if an app is about to expire while its device is away.
- Choose how many days before they expire apps are refreshed.
- Refresh and install over a VPN such as Tailscale while your phone is on another Wi-Fi network (iOS 17.4 or later). Installing a whole app this way is slow.
- Phones are found on Wi-Fi within seconds and kept awake while an app is sent.

**Your Apple account**
- See how many App IDs are left, and delete App IDs or revoke certificates.
- Sessions and signing keys are kept in the system keychain.
- If an Anisette server is down, another one takes over. You can pick the server, or use your own, in the settings. On a Mac, you can also do without any server.
- Sign-in errors say what went wrong and offer a fix.

**Your device**
- List the apps that don't come from the App Store with their sizes, and uninstall them.
- Take screenshots, read logs, and turn on JIT for an app.

**The app itself**
- An interface of its own with a guided setup, in light and dark: as your system, or as you choose.
- Updates download by themselves and install on restart.
- A full installer on Windows.
- Lower memory use and faster installs.

## Install

Download the file for your system from the [releases page](https://github.com/DevYatsu/ympactor/releases).

| System | File | Good to know |
|--------|------|--------------|
| macOS | `arm64.dmg` for Apple silicon, `x86_64.dmg` for Intel | If macOS blocks the app, choose **Open Anyway** in System Settings › Privacy & Security. |
| Windows | `-setup.exe` | Needs [iTunes](https://support.apple.com/en-us/106372) for Apple's device drivers. |
| Linux | `.AppImage` | Needs `usbmuxd`, which most distributions include. If your phone isn't found, plug it in, then restart Ympactor. |

With a free Apple ID, Apple limits you to 3 apps per device, and each works for 7 days before it must be refreshed. Ympactor does that by itself while it is open and can reach your device.

To build Ympactor, see the [contributing guide](CONTRIBUTING.md). To translate it, copy `locales/en.toml` to `locales/<language>.toml` and translate the copy.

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
