# PLUGINS rows with no still

Each row below was checked against the running Electron QA app (drawer, Skills panel, picker, palette) before being listed. Grouped by reason.

## nothing a still can show: attribute-only state, animation, resize, transient loading state, a flagged or missing skill the QA home does not have, destructive delete, or a drag/file-drop (no such step). Tried: Skills picker and directory (no empty or locked state reachable)

PLUGINS-003: nothing a still can show
PLUGINS-009: nothing a still can show
PLUGINS-010: nothing a still can show
PLUGINS-028: nothing a still can show
PLUGINS-029: nothing a still can show
PLUGINS-417: nothing a still can show
PLUGINS-418: nothing a still can show
PLUGINS-421: nothing a still can show
PLUGINS-424: nothing a still can show
PLUGINS-426: nothing a still can show
PLUGINS-427: nothing a still can show
PLUGINS-432: nothing a still can show
PLUGINS-437: nothing a still can show
PLUGINS-450: nothing a still can show
PLUGINS-452: nothing a still can show
PLUGINS-453: nothing a still can show
PLUGINS-436: nothing a still can show (Remove exists only on project, user or registry skills; the QA home has none, only built-in ones)
APPB-403: nothing a still can show (same cause as PLUGINS-436)

## needs the Electron shell: native file picker, browser hand-off, deep link or installer; QA runs the renderer in headless Chromium with no picker. Tried: Plugins > Installed shows 'Installing from a file needs the LUCID desktop app.'

PLUGINS-005: needs the Electron shell
PLUGINS-035: needs the Electron shell
PLUGINS-036: needs the Electron shell
PLUGINS-037: needs the Electron shell
PLUGINS-038: needs the Electron shell
PLUGINS-127: needs the Electron shell
PLUGINS-128: needs the Electron shell
PLUGINS-129: needs the Electron shell
PLUGINS-130: needs the Electron shell
PLUGINS-131: needs the Electron shell
PLUGINS-132: needs the Electron shell
PLUGINS-133: needs the Electron shell
PLUGINS-134: needs the Electron shell
PLUGINS-135: needs the Electron shell
PLUGINS-136: needs the Electron shell
PLUGINS-265: needs the Electron shell
PLUGINS-266: needs the Electron shell
PLUGINS-267: needs the Electron shell
PLUGINS-269: needs the Electron shell
PLUGINS-270: needs the Electron shell
PLUGINS-271: needs the Electron shell
PLUGINS-414: needs the Electron shell
PLUGINS-484: needs the Electron shell
PLUGINS-488: needs the Electron shell
PLUGINS-489: needs the Electron shell
PLUGINS-500: needs the Electron shell

## needs a real provider or credentials: signed-in store account, entitlement, checkout, government access, installed plugin or purchase state. The QA engine has no store config: pressing Sign in to buy shows the toast 'Sign-in is not available' (see PLUGINS-SIGNIN), so every signed-in or owned state is out of reach

PLUGINS-025: needs a real provider or credentials
PLUGINS-042: needs a real provider or credentials
PLUGINS-043: needs a real provider or credentials
PLUGINS-044: needs a real provider or credentials
PLUGINS-045: needs a real provider or credentials
PLUGINS-046: needs a real provider or credentials
PLUGINS-047: needs a real provider or credentials
PLUGINS-048: needs a real provider or credentials
PLUGINS-049: needs a real provider or credentials
PLUGINS-050: needs a real provider or credentials
PLUGINS-051: needs a real provider or credentials
PLUGINS-052: needs a real provider or credentials
PLUGINS-053: needs a real provider or credentials
PLUGINS-054: needs a real provider or credentials
PLUGINS-055: needs a real provider or credentials
PLUGINS-056: needs a real provider or credentials
PLUGINS-060: needs a real provider or credentials
PLUGINS-062: needs a real provider or credentials
PLUGINS-064: needs a real provider or credentials
PLUGINS-065: needs a real provider or credentials
PLUGINS-070: needs a real provider or credentials
PLUGINS-071: needs a real provider or credentials
PLUGINS-072: needs a real provider or credentials
PLUGINS-073: needs a real provider or credentials
PLUGINS-074: needs a real provider or credentials
PLUGINS-075: needs a real provider or credentials
PLUGINS-076: needs a real provider or credentials
PLUGINS-077: needs a real provider or credentials
PLUGINS-078: needs a real provider or credentials
PLUGINS-079: needs a real provider or credentials
PLUGINS-080: needs a real provider or credentials
PLUGINS-081: needs a real provider or credentials
PLUGINS-082: needs a real provider or credentials
PLUGINS-083: needs a real provider or credentials
PLUGINS-084: needs a real provider or credentials
PLUGINS-085: needs a real provider or credentials
PLUGINS-086: needs a real provider or credentials
PLUGINS-087: needs a real provider or credentials
PLUGINS-088: needs a real provider or credentials
PLUGINS-089: needs a real provider or credentials
PLUGINS-090: needs a real provider or credentials
PLUGINS-091: needs a real provider or credentials
PLUGINS-092: needs a real provider or credentials
PLUGINS-093: needs a real provider or credentials
PLUGINS-094: needs a real provider or credentials
PLUGINS-095: needs a real provider or credentials
PLUGINS-096: needs a real provider or credentials
PLUGINS-097: needs a real provider or credentials
PLUGINS-120: needs a real provider or credentials
PLUGINS-121: needs a real provider or credentials
PLUGINS-122: needs a real provider or credentials
PLUGINS-123: needs a real provider or credentials
PLUGINS-124: needs a real provider or credentials
PLUGINS-125: needs a real provider or credentials
PLUGINS-126: needs a real provider or credentials
PLUGINS-138: needs a real provider or credentials
PLUGINS-139: needs a real provider or credentials
PLUGINS-140: needs a real provider or credentials
PLUGINS-141: needs a real provider or credentials
PLUGINS-142: needs a real provider or credentials
PLUGINS-144: needs a real provider or credentials
PLUGINS-145: needs a real provider or credentials
PLUGINS-146: needs a real provider or credentials
PLUGINS-256: needs a real provider or credentials
PLUGINS-261: needs a real provider or credentials
PLUGINS-262: needs a real provider or credentials
PLUGINS-263: needs a real provider or credentials
PLUGINS-264: needs a real provider or credentials
PLUGINS-272: needs a real provider or credentials
PLUGINS-275: needs a real provider or credentials
PLUGINS-277: needs a real provider or credentials
PLUGINS-278: needs a real provider or credentials
PLUGINS-279: needs a real provider or credentials
PLUGINS-280: needs a real provider or credentials
PLUGINS-281: needs a real provider or credentials
PLUGINS-282: needs a real provider or credentials
PLUGINS-283: needs a real provider or credentials
PLUGINS-284: needs a real provider or credentials
PLUGINS-285: needs a real provider or credentials
PLUGINS-286: needs a real provider or credentials
PLUGINS-287: needs a real provider or credentials
PLUGINS-288: needs a real provider or credentials
PLUGINS-289: needs a real provider or credentials
PLUGINS-301: needs a real provider or credentials
PLUGINS-302: needs a real provider or credentials
PLUGINS-303: needs a real provider or credentials
PLUGINS-304: needs a real provider or credentials
PLUGINS-305: needs a real provider or credentials
PLUGINS-306: needs a real provider or credentials
PLUGINS-307: needs a real provider or credentials
PLUGINS-308: needs a real provider or credentials
PLUGINS-309: needs a real provider or credentials
PLUGINS-310: needs a real provider or credentials
PLUGINS-311: needs a real provider or credentials
PLUGINS-492: needs a real provider or credentials
PLUGINS-494: needs a real provider or credentials
PLUGINS-496: needs a real provider or credentials

## add-on the QA engine lacks: Herd card reads 'Not in this build' (see PLUGINS-FREE-SCROLL), so Install, Open, Update and Remove never appear; 104 and 290 are a transient state before the engine answers

PLUGINS-104: add-on the QA engine lacks
PLUGINS-107: add-on the QA engine lacks
PLUGINS-108: add-on the QA engine lacks
PLUGINS-109: add-on the QA engine lacks
PLUGINS-110: add-on the QA engine lacks
PLUGINS-111: add-on the QA engine lacks
PLUGINS-112: add-on the QA engine lacks
PLUGINS-113: add-on the QA engine lacks
PLUGINS-114: add-on the QA engine lacks
PLUGINS-290: add-on the QA engine lacks
PLUGINS-292: add-on the QA engine lacks
PLUGINS-293: add-on the QA engine lacks
PLUGINS-294: add-on the QA engine lacks
PLUGINS-295: add-on the QA engine lacks
PLUGINS-296: add-on the QA engine lacks
PLUGINS-297: add-on the QA engine lacks
PLUGINS-298: add-on the QA engine lacks
PLUGINS-299: add-on the QA engine lacks
PLUGINS-300: add-on the QA engine lacks

## another platform: Windows only (Authenticode check); QA engine runs on Linux

PLUGINS-268: another platform
PLUGINS-312: another platform
PLUGINS-313: another platform

## engine-only or background behavior with nothing on screen (plugin runtime, autostart, ports, env config, vault, token renewal, gate)

PLUGINS-353: engine-only or background behavior with nothing on screen (plugin runtime, autostart, ports, env config, vault, token renewal, gate)
PLUGINS-354: engine-only or background behavior with nothing on screen (plugin runtime, autostart, ports, env config, vault, token renewal, gate)
PLUGINS-355: engine-only or background behavior with nothing on screen (plugin runtime, autostart, ports, env config, vault, token renewal, gate)
PLUGINS-356: engine-only or background behavior with nothing on screen (plugin runtime, autostart, ports, env config, vault, token renewal, gate)
PLUGINS-357: engine-only or background behavior with nothing on screen (plugin runtime, autostart, ports, env config, vault, token renewal, gate)
PLUGINS-358: engine-only or background behavior with nothing on screen (plugin runtime, autostart, ports, env config, vault, token renewal, gate)
PLUGINS-359: engine-only or background behavior with nothing on screen (plugin runtime, autostart, ports, env config, vault, token renewal, gate)
PLUGINS-360: engine-only or background behavior with nothing on screen (plugin runtime, autostart, ports, env config, vault, token renewal, gate)
PLUGINS-361: engine-only or background behavior with nothing on screen (plugin runtime, autostart, ports, env config, vault, token renewal, gate)
PLUGINS-362: engine-only or background behavior with nothing on screen (plugin runtime, autostart, ports, env config, vault, token renewal, gate)
PLUGINS-383: engine-only or background behavior with nothing on screen (plugin runtime, autostart, ports, env config, vault, token renewal, gate)
PLUGINS-397: engine-only or background behavior with nothing on screen (plugin runtime, autostart, ports, env config, vault, token renewal, gate)
PLUGINS-399: engine-only or background behavior with nothing on screen (plugin runtime, autostart, ports, env config, vault, token renewal, gate)
PLUGINS-400: engine-only or background behavior with nothing on screen (plugin runtime, autostart, ports, env config, vault, token renewal, gate)
PLUGINS-485: engine-only or background behavior with nothing on screen (plugin runtime, autostart, ports, env config, vault, token renewal, gate)
PLUGINS-486: engine-only or background behavior with nothing on screen (plugin runtime, autostart, ports, env config, vault, token renewal, gate)
PLUGINS-487: engine-only or background behavior with nothing on screen (plugin runtime, autostart, ports, env config, vault, token renewal, gate)
PLUGINS-491: engine-only or background behavior with nothing on screen (plugin runtime, autostart, ports, env config, vault, token renewal, gate)
PLUGINS-493: engine-only or background behavior with nothing on screen (plugin runtime, autostart, ports, env config, vault, token renewal, gate)
PLUGINS-497: engine-only or background behavior with nothing on screen (plugin runtime, autostart, ports, env config, vault, token renewal, gate)
PLUGINS-498: engine-only or background behavior with nothing on screen (plugin runtime, autostart, ports, env config, vault, token renewal, gate)
PLUGINS-499: engine-only or background behavior with nothing on screen (plugin runtime, autostart, ports, env config, vault, token renewal, gate)
PLUGINS-501: engine-only or background behavior with nothing on screen (plugin runtime, autostart, ports, env config, vault, token renewal, gate)
PLUGINS-502: engine-only or background behavior with nothing on screen (plugin runtime, autostart, ports, env config, vault, token renewal, gate)
PLUGINS-503: engine-only or background behavior with nothing on screen (plugin runtime, autostart, ports, env config, vault, token renewal, gate)

## needs a real provider: Skill Studio Analyze stays 'Analyzing your week...' with the scripted fake agent (see PLUGINS-SKILL-STUDIO-ANALYZE)

PLUGINS-442: needs a real provider
PLUGINS-443: needs a real provider
PLUGINS-444: needs a real provider

## build flavor: Creator flavor only; the QA engine build is not Creator

PLUGINS-474: build flavor
PLUGINS-475: build flavor
PLUGINS-476: build flavor
PLUGINS-477: build flavor
PLUGINS-478: build flavor

