Lucid Agent is now a native app. It has the same name, icon and `lucid://` links as before, and it takes the place
of the old one.

## Before you update

**Quit the old app first.** At its first start the new app copies your settings and data into a folder of its own. It
only reads the old folder, and it will not copy while the old app is open.

**Older Linux: choose Later.** The app needs glibc 2.35 or newer (Ubuntu 22.04, Debian 12, Fedora 36). On an older
system the 2.8.4 deb still offers the update at every start. Choose Later; 2.8.4 keeps working.

## How to get it

- Windows: install the update when the app offers it, or run `LucidAgent-Setup.exe`.
- Linux deb and rpm: install the update when the app offers it, or install the new package.
- Linux AppImage: download the new AppImage yourself and start it instead of the old file. 2.8.4 does not offer this
  version, and "Check for updates" there only says that the download failed.
- macOS: `brew upgrade`, or download `LucidAgent-mac-arm64.zip` and replace the app in Applications.

After an update by MSI, deb or rpm, scheduled jobs wait until you have opened the app once.

## No longer there

- Intel Macs. 2.8.4 stays as it is; its update check reports "ZIP file not provided".
- Linux on arm64.
- The Windows portable exe and the appx.
- The Mac `.pkg` files.
- Tk windows in Python tools that use the bundled Python.
