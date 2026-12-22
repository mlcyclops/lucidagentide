# WORKSPACE rows not captured

Covered by entries: 96 of 563 rows. The rest are listed below by reason.

## 1-26: needs the Electron shell: the agent browser is a separate Electron BrowserWindow driven by main.ts

25 rows: 001, 002, 003, 004, 005, 006, 007, 008, 009, 010, 011, 012, 013, 014, 015, 016, 017, 019, 020, 021, 022, 023, 024, 025, 026

## 27-44: needs the Chrome extension, native messaging host or admin policy on the machine; the QA engine has none

11 rows: 030, 031, 032, 036, 037, 038, 039, 040, 041, 043, 044

## 45-85: agent tool behavior (preview_open, preview_inspect, auto-open on write) with nothing on screen, or needs a real agent writing files; the scripted fake agent does not write pages

37 rows: 045, 046, 047, 049, 051, 052, 053, 054, 055, 056, 057, 058, 059, 060, 062, 063, 064, 065, 066, 067, 068, 069, 070, 071, 072, 073, 074, 075, 076, 077, 078, 079, 080, 081, 082, 083, 084

## 86-136: preview sandbox, inlining, CSP and banners need a previewable page on disk; engine-side behavior, or needs the agent to write one

39 rows: 087, 088, 089, 090, 094, 095, 096, 097, 098, 100, 101, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111, 112, 113, 114, 115, 116, 117, 118, 119, 120, 121, 122, 123, 124, 125, 126, 127, 132, 136

## 137-176: needs the desktop shell (capturePage), a live phone share, a picked element in a written page, or is engine-only

36 rows: 138, 139, 140, 142, 143, 144, 145, 146, 147, 149, 150, 152, 153, 154, 155, 156, 157, 158, 159, 160, 161, 162, 163, 164, 165, 166, 167, 168, 169, 170, 171, 172, 173, 174, 175, 176

## 177-231: preview curtain, composer chip and lane preview chips need an agent writing an HTML page; probe frames are invisible

50 rows: 177, 178, 179, 180, 181, 182, 183, 184, 185, 186, 187, 188, 189, 190, 191, 192, 193, 194, 195, 196, 197, 198, 199, 200, 201, 202, 203, 205, 206, 209, 210, 213, 214, 215, 216, 217, 218, 219, 220, 221, 222, 223, 224, 225, 226, 227, 228, 229, 230, 231

## 232-308: commit panel needs a fleet agent with a git repo and staged files, or brokered git (Windows AppContainer) with nothing on screen

59 rows: 232, 233, 234, 235, 236, 237, 238, 239, 240, 241, 242, 243, 244, 245, 251, 252, 253, 254, 255, 256, 261, 263, 264, 265, 269, 271, 275, 276, 277, 278, 279, 280, 281, 282, 283, 284, 285, 286, 287, 288, 289, 290, 291, 292, 293, 294, 295, 296, 297, 298, 300, 301, 302, 303, 304, 305, 306, 307, 308

## 309-333: fleet spawn form with repo URL and clone, vault tokens, or needs credentials or a real clone

17 rows: 309, 310, 311, 312, 313, 314, 315, 316, 317, 318, 319, 320, 325, 330, 331, 332, 333

## 334-365: repo identity, chip and GitHub list need a git repo with a hosted remote or gh sign-in, or are engine-only

21 rows: 338, 340, 342, 348, 349, 350, 351, 352, 353, 354, 355, 356, 357, 358, 359, 360, 361, 362, 363, 364, 365

## 366-434: workspace switch, clone, setup offer or repo chip needs a git repo or a real folder switch (restarts the agent) outside the QA fixture

45 rows: 368, 369, 374, 375, 377, 380, 387, 389, 392, 393, 394, 395, 396, 397, 398, 399, 400, 401, 402, 403, 404, 405, 406, 407, 408, 409, 410, 411, 412, 413, 414, 415, 416, 417, 418, 419, 425, 426, 427, 428, 429, 430, 431, 432, 433

## 435-465: IDE panel needs Monaco from a chat code block or a written file; the scripted reply has none

30 rows: 435, 436, 437, 438, 439, 440, 441, 442, 443, 444, 445, 446, 447, 448, 449, 450, 451, 452, 453, 454, 455, 457, 458, 459, 460, 461, 462, 463, 464, 465

## 466-491: code graph build, symbol graph and chat history import need a code workspace, a real export folder or a model call

22 rows: 469, 470, 471, 472, 473, 474, 475, 476, 477, 478, 479, 480, 481, 482, 483, 484, 485, 486, 487, 488, 489, 490

## 492-545: sessions list rows, badges, archive and delete need saved sessions or live agents; a fresh QA home has none

23 rows: 501, 502, 504, 505, 510, 511, 513, 514, 515, 521, 522, 523, 524, 525, 527, 530, 534, 536, 538, 539, 542, 543, 544

## 546-601: archive and delete results, session switching and restored activity need saved sessions, agents or engine restarts

34 rows: 547, 556, 559, 565, 566, 567, 568, 569, 570, 571, 572, 573, 574, 577, 580, 581, 582, 583, 585, 586, 587, 588, 590, 591, 592, 593, 594, 595, 596, 597, 598, 599, 600, 601

## 602-627: export and import result flows need a native save or open dialog, saved sessions or a history file

9 rows: 607, 616, 617, 618, 619, 620, 621, 625, 626

## 628-700: recovery supervisor needs the engine or agent child to fail mid turn

9 rows: 628, 629, 630, 631, 632, 633, 634, 635, 636
