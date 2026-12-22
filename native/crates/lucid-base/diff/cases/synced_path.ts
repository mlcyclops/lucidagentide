// Differential cases for desktop/synced_path.ts. Records: { fn, input, output }.
// Host path rules are node's POSIX ones (the fixture is generated on a POSIX host); inputs are absolute so the
// working folder never shows up in an output.
import { isSyncedPath, syncedRoots } from "../../../../../desktop/synced_path.ts";

type Rec = { fn: string; input: unknown; output: unknown };
type Opts = { env: Record<string, string>; home: string; platform: NodeJS.Platform };

const HOME = "/home/ada";
const o = (platform: NodeJS.Platform, env: Record<string, string> = {}, home = HOME): Opts => ({ env, home, platform });

const ROOTS: Opts[] = [
  o("linux"),
  o("darwin"),
  o("win32"),
  o("win32", { APPDATA: "/home/ada/AppData/Roaming", OneDrive: "/od", OneDriveCommercial: "/odc", OneDriveConsumer: "/od" }),
  o("linux", { APPDATA: "/home/ada/AppData/Roaming" }),
  o("linux", { OneDrive: "relative/od", OneDriveCommercial: "", onedrive: "/lower" }),
  o("darwin", { OneDrive: "/home/ada/OneDrive/" }),
  o("linux", {}, "relative-home"),
  o("linux", {}, "/"),
  o("darwin", { OneDrive: "/x/../y//z/." }, "/home/ünï/日本"),
  o("win32", { APPDATA: "C:\\Users\\a\\AppData\\Roaming" }),
  o("linux", {}, "/home/ada/"),
];

const PATHS: [string, Opts][] = [
  ["/home/ada/Work Sync/keys/a.txt", o("win32", { OneDrive: "/home/ada/Work Sync" })],
  ["/home/ada/Work Sync Other/a.txt", o("win32", { OneDrive: "/home/ada/Work Sync" })],
  ["/home/ada/Work Sync", o("linux", { OneDrive: "/home/ada/Work Sync" })],
  ["/home/ada/AppData/Roaming/x", o("win32", { APPDATA: "/home/ada/AppData/Roaming" })],
  ["/home/ada/AppData/Roaming/x", o("linux", { APPDATA: "/home/ada/AppData/Roaming" })],
  ["/home/ada/AppData/Local/Temp/x", o("win32", { APPDATA: "/home/ada/AppData/Roaming" })],
  ["/data/OneDrive - Contoso/Desktop/a.txt", o("linux")],
  ["/data/Dropbox (Team)/a.txt", o("linux")],
  ["/data/dropbox ()/a.txt", o("linux")],
  ["/data/OneDrive -/a.txt", o("linux")],
  ["/Users/ada/Library/Mobile Documents/x", o("linux")],
  ["/Users/ada/Library/CloudStorage/GoogleDrive-ada/a.txt", o("linux")],
  ["/mnt/Google Drive/a.txt", o("linux")],
  ["/mnt/googledrive/a.txt", o("linux")],
  ["/mnt/My Drive/a.txt", o("linux")],
  ["/mnt/MyDrive/a.txt", o("linux")],
  ["/srv/Box Sync/a.txt", o("linux")],
  ["/srv/BOX/a.txt", o("linux")],
  ["/srv/Boxes/a.txt", o("linux")],
  ["/srv/iCloudDrive/a.txt", o("linux")],
  ["/srv/iCloud  Drive/a.txt", o("linux")],
  ["/srv/pCloud Drive/a", o("linux")],
  ["/srv/sync.com/a", o("linux")],
  ["/srv/syncXcom/a", o("linux")],
  ["/srv/Nextcloud/a", o("linux")],
  ["/srv/ownCloud/a", o("linux")],
  ["/srv/MEGA/a", o("linux")],
  ["/srv/megasync/a", o("linux")],
  ["/tmp/lucid-secret-x/a.txt", o("linux")],
  ["/run/user/1000/a.txt", o("linux")],
  ["/data/onedrive-notes-archive/a.txt", o("linux")],
  ["/data/x\\Dropbox\\y", o("linux")],
  ["/data/OneDrive - Ünïcødé 日本/a", o("linux")],
  ["/data/OneDrive - a\u2028b/a", o("linux")],
  ["/HOME/ADA/ONEDRIVE/X", o("win32", { OneDrive: "/home/ada/OneDrive" })],
  ["/HOME/ADA/WORK/X", o("win32", { OneDrive: "/home/ada/Work" })],
  ["/HOME/ADA/WORK/X", o("darwin", { OneDrive: "/home/ada/Work" })],
  ["/HOME/ADA/WORK/X", o("linux", { OneDrive: "/home/ada/Work" })],
  ["/home/ada/Dropbox/a", o("darwin")],
  ["/home/ada/Dropbox", o("linux")],
  ["/home/ada/Dropboxed/a", o("linux", {}, "/elsewhere")],
  ["/home/ada/Library/CloudStorage", o("darwin", {}, "/home/ada")],
  ["/home/ada/x/../Dropbox/a", o("linux", {}, "/elsewhere")],
  ["/home/ada/Dropbox/../a", o("linux", {}, "/elsewhere")],
  ["//home//ada//Box//a", o("linux", {}, "/elsewhere")],
  ["/anything", o("linux", { OneDrive: "/" })],
  ["/", o("linux")],
  ["/home/ünï/日本/OneDrive/x", o("win32", {}, "/home/ünï/日本")],
  ["/home/ÜNÏ/日本/onedrive2/x", o("darwin", { OneDrive: "/home/ünï/日本/OneDrive2" })],
];

export function cases(): unknown {
  const out: Rec[] = [];
  for (const opts of ROOTS) out.push({ fn: "syncedRoots", input: opts, output: syncedRoots(opts) });
  for (const [p, opts] of PATHS) out.push({ fn: "isSyncedPath", input: [p, opts], output: isSyncedPath(p, opts) });
  return out;
}
