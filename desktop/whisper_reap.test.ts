// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, test } from "bun:test";
import { whisperListenerAction } from "./whisper_reap.ts";

describe("whisperListenerAction", () => {
  const managed = "/opt/Lucid Agent/whisper/whisper-server";
  test("the managed binary is stopped", () => {
    expect(whisperListenerAction(managed, managed, "linux")).toBe("stop");
  });
  test("another program, or one with the same name elsewhere, is left running", () => {
    expect(whisperListenerAction("/usr/bin/python3", managed, "linux")).toBe("leave");
    expect(whisperListenerAction("/home/u/bin/whisper-server", managed, "linux")).toBe("leave");
  });
  test("an unknown image or no managed binary leaves it running", () => {
    expect(whisperListenerAction(null, managed, "linux")).toBe("leave");
    expect(whisperListenerAction(managed, null, "linux")).toBe("leave");
  });
  test("win32 compares paths case-insensitively and with either slash", () => {
    const win = "C:\\Program Files\\Lucid\\whisper-server.exe";
    expect(whisperListenerAction("c:/program files/lucid/WHISPER-SERVER.EXE", win, "win32")).toBe("stop");
    expect(whisperListenerAction("C:\\Tools\\whisper-server.exe", win, "win32")).toBe("leave");
  });
  test("POSIX paths are case-sensitive", () => {
    expect(whisperListenerAction(managed.toUpperCase(), managed, "linux")).toBe("leave");
  });
});
