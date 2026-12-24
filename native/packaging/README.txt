Lucid Agent (Rust)

The Rust version of Lucid Agent. It is a preview, without an update function.

Install
  Linux    Run ./install.sh. It copies this folder to ~/.local/opt/lucid-agent-rust and adds a menu entry.
           ./install.sh --remove takes both away. You can also start ./lucid-app right here.
           It needs glibc 2.35 or newer and libxkbcommon-x11 (Debian, Ubuntu: libxkbcommon-x11-0).
           Showing web pages needs WebKitGTK 4.1: libwebkit2gtk-4.1-0 (Debian, Ubuntu), webkit2gtk4.1 (Fedora),
           webkit2gtk-4.1 (Arch). Everything else works without it.
  macOS    Move the app to Applications. macOS 13 or newer, Apple silicon. The first start needs a right click
           on the app and Open.
  Windows  Unpack the whole folder and start lucid-app.exe.

Beside an installed Lucid Agent
  Both can be open at the same time. This app is an instance of its own, with its own data folder:
    Linux    ~/.config/LucidAgentIDE-5329
    macOS    ~/Library/Application Support/LucidAgentIDE-5329
    Windows  %APPDATA%\LucidAgentIDE-5329
  lucid:// links still open the installed Lucid Agent.

  You find again what lies in ~/.omp: your sessions, settings, model list, and the sign-ins of the agent.
  You do not find again what lies in the data folder of the other app: security findings and usage figures,
  incidents, installed add-ons and their data, Fleet boards and held agents, paired devices, folders you
  allowed for the sandbox, Creator projects, and the window's own settings. Nothing of it is changed or lost.
