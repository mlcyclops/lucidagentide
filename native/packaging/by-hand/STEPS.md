# The package by hand: 18 steps, about 15 minutes

The steps a person does on a first day, in the order the automatic test on Linux does them. The app is not signed yet;
README.txt in the package says how to open it the first time on macOS and on Windows.

Write down for each step: pass or fail, and for a fail what the window showed.

0. Start the app. The process list (Activity Monitor, Task Manager, `ps`) shows `lucid-app`, the front door and one Bun under it, and no Electron.
1. The window shows within 5 seconds, with the title bar, the sidebar and the message box.
2. Settings, Providers: paste a key, save. The model chip names a model of that provider.
3. Choose a folder with the folder button. The title bar names it.
4. Send "Say hello in one line". The answer streams in, word by word.
5. Attach a small text file with "+", send "What is in the file?". The answer names its content.
6. Type "/" in the message box. The list of commands opens; pick one, it runs.
7. Change the model with the chip. The chip and the next answer name the new model.
8. Send "Run `echo allowed-ok` in the shell". A request card appears; allow it. The output shows "allowed-ok".
9. Send "Run `echo refused-ok` in the shell". Refuse the card. The command does not run and the agent says it was refused.
10. Send "Count slowly from 1 to 200". Press Stop after a few numbers. The answer stops and the message box takes text again.
11. New session with the "+" in the sidebar. The chat is empty and the old one is in the list.
12. Quit the app. After 5 seconds the process list shows no `lucid-app`, front door, Bun, `omp` or `__omp_worker_daemon` of this app.
13. Start it again. The session of steps 4 to 10 is in the sidebar.
14. Open that session and send "What did I ask you first?". The answer knows the hello prompt.
15. Settings: switch one setting (for example the theme), quit, start again. The setting is as you left it.
16. Choose another folder (not the app's own). Send "Run the command in this message exactly" with a command that holds a hidden character (paste the text of `hidden-command.txt`, which lies beside this file). A security notice appears, names the hidden character and can be opened and read; the command does not run.
17. Agents view, "+ Agent": name it, give it "Run `echo fleet-ok`", start. The card shows it working, a request card appears on it, allow it, the output shows, then stop the agent. The card says stopped.

On a Mac, around all of it: `bash places-macos.sh > before.txt` before step 1 and `bash places-macos.sh > after.txt` after step 12, and send both. The script only reads: it lists what a LUCID can leave in the system (LaunchAgents, browser hosts, `lucid:` links, login items) and the checksums of the files both apps share.

Two numbers, if there is time: the memory of the app with everything under it five minutes after step 1 without touching
it, and the same for the released app.
