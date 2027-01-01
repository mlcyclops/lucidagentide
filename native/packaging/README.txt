Lucid Agent (Rust)

The Rust version of Lucid Agent. It is a preview, without an update function, and it is not signed yet.

Install
  Linux    Run ./install.sh. It copies this folder to ~/.local/opt/lucid-agent-rust and adds a menu entry.
           ./install.sh --remove takes them away. You can also start ./lucid-app right here. If you move the
           installed folder, the menu entry and the link point to nothing: run install.sh again instead.
           It needs glibc 2.35 or newer (Ubuntu 22.04, Debian 12, Fedora 36) and what a desktop has: on Debian
           and Ubuntu libxkbcommon-x11-0, libxcursor1, libxi6, libxrandr2, libgl1 and libegl1.
           Install bubblewrap for the sandbox: without it the commands of the agent run without one.
           Web pages will need WebKitGTK 4.1: libwebkit2gtk-4.1-0 (Debian, Ubuntu), webkit2gtk4.1 (Fedora),
           webkit2gtk-4.1 (Arch). Everything else works without it. The agent's own browser window needs bubblewrap
           and xdg-dbus-proxy as well: its pages are shown in WebKitGTK's sandbox, and it does not open without.
  macOS    macOS 13 or newer, Apple silicon. Move the app to Applications and open it. macOS says that it cannot
           check the app: choose Done, not Move to Trash. Then open System Settings, Privacy & Security, scroll
           down to the line about Lucid Agent (Rust), choose Open Anyway and confirm. This is needed once. On macOS
           13 and 14 a right click on the app and Open does the same.
  Windows  Unpack the whole folder and start lucid-app.exe. Windows may show "Windows protected your PC": choose
           More info, then Run anyway. Without that button, your organization has turned it off. If
           Windows says that Smart App Control blocked the app, this preview cannot run there until it is signed.
           Without OpenGL 2 (virtual machine, remote desktop) the app draws in software, which it brings along.
           Preparing the sandbox (the step Windows asks your consent for) keeps one copy of its helper and one
           start task per PC, shared with an installed Lucid Agent: done here, it replaces those of the other.

The lucid command in a terminal
  Linux    lucid, when install.sh made the link ~/.local/bin/lucid (it does when there is no lucid yet). Else
           ~/.local/opt/lucid-agent-rust/resources/repo/bin/lucid, or resources/repo/bin/lucid in the unpacked folder.
  macOS    "/Applications/Lucid Agent (Rust).app/Contents/Resources/repo/bin/lucid", after the app was opened once
           as above.
  Windows  lucid.exe, in the folder resources\repo\bin of the unpacked folder. Do not put that folder on
           PATH: a lucid started with it there starts no session yet. Its sessions are not contained by a sandbox.
  lucid here uses the Bun, omp and Python of this package; LUCID_BUN_BIN, LUCID_OMP_BIN and SCANNER_PYTHON
  are ignored.
  lucid --help lists what it does; herd, kb, agent-firewall and browser-relay are not in this package yet.
  lucid check says whether a session can start.
  Beside an installed Lucid Agent, open the app once first: until then lucid starts no session or job.

Not in this preview
  The editor extensions, the browser relay for Chrome, and jobs that run while the app is closed. A job armed here
  runs while the app is open.

Disk space
  The folder takes 550 to 620 MB, by system. At its first start the app copies the engine into its data folder, about
  450 MB more, so that agents go on while the app is replaced. install.sh --remove deletes that copy too.

Beside an installed Lucid Agent
  Quit the installed Lucid Agent for the first start of this app: it copies your data then. Afterwards both can be
  open at the same time. This app is an instance of its own, with its own data folder:
    Linux    ~/.config/LucidAgentIDE-5329
    macOS    ~/Library/Application Support/LucidAgentIDE-5329
    Windows  %APPDATA%\LucidAgentIDE-5329
  lucid:// links still open the installed Lucid Agent.
  One file of the browser relay is written here although this app does not install the relay: omp, the agent
  program inside, notes its version in ~/.omp/browser-relay/installs.json at its start when a relay is installed.

  Before its first start this app copies your settings, your keys and your jobs, which both apps use, to
  ~/.omp/lucid-preview-backup-<date> (the date of that day, UTC). It does so once. To put them back, close both
  apps, then:
    cp ~/.omp/lucid-preview-backup-<date>/lucid-gui.json ~/.omp/lucid-gui.json
    cp ~/.omp/lucid-preview-backup-<date>/lucid-engine-vault/secrets.v1.json ~/.omp/lucid-engine-vault/secrets.v1.json
    cp ~/.omp/lucid-preview-backup-<date>/lucid-scheduled-jobs.json ~/.omp/lucid-scheduled-jobs.json
  On Windows ~ is %USERPROFILE% and the command is copy. A file that was not there has no copy.

  Both apps use what lies in ~/.omp: your sessions, your model list and the sign-ins of the agent.
  At its first start this app copies the rest from the data folder of the other app: settings, security findings
  and usage figures, incidents, installed add-ons and their data, Fleet boards, paired devices, folders you allowed
  for the sandbox, and Creator projects. The other app's folder is only read. From then on each app keeps its own:
  what you change in one does not show in the other.
  Not copied: the window's own settings, such as theme and layout, and agents the other app still holds.
  A data folder that an earlier preview has used gets no copy. To get one, quit both apps, rename that folder, and
  start this app again.

Licence
  LICENSE.txt is the licence of Lucid Agent. The folder licenses has the notices of everything others made; packages
  under node_modules have theirs beside them. The MP3 and WAV reader, symphonia, is under the Mozilla Public License 2.0;
  its source, unchanged, is at https://crates.io/crates/symphonia.
