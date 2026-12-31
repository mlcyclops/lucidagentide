Lucid Agent

It takes the place of the Lucid Agent you had: same name, same icon, same lucid:// links. At its first start it
copies your settings and data into a data folder of its own and only reads the old one. If the old app is still
open then, quit it first.

Data folder
  Linux    ~/.config/LucidAgentIDE
  macOS    ~/Library/Application Support/LucidAgentIDE
  Windows  %APPDATA%\LucidAgentIDE
Sessions, your model list and sign-ins of the agent stay in ~/.omp (%USERPROFILE%\.omp on Windows), as before.
Before the first start the settings, keys and jobs there are copied once to ~/.omp/lucid-preview-backup-<date>
(the preview's name; it is the same copy).

Linux
  The deb and rpm put the app in /opt/LucidAgentIDE. It needs glibc 2.39 or newer (Ubuntu 24.04, Debian 13,
  Fedora 40). Install bubblewrap for the sandbox, and xdg-dbus-proxy for the agent's own browser window.

The lucid command in a terminal
  Windows  lucid, once the app has been opened.
  macOS    Installed with Homebrew: lucid. Else
           /Applications/LucidAgentIDE.app/Contents/Resources/repo/bin/lucid
  Linux    /opt/LucidAgentIDE/resources/repo/bin/lucid

Licence
  LICENSE.txt is the licence of Lucid Agent. The folder licenses has the notices of everything others made; packages
  under node_modules have theirs beside them. The MP3 and WAV reader, symphonia, is under the Mozilla Public License 2.0;
  its source, unchanged, is at https://crates.io/crates/symphonia.
