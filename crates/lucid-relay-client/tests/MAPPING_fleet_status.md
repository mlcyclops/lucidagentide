# fleet_status mapping

Source: desktop/collab/fleet_status.test.ts (11 tests) -> tests/ts_fleet_status.rs (11 tests).
`LANE_STATUS_WORDS[s]` -> `lane_status_word(s)`; `progress.liveness.state` -> `liveness_state`; the TS `live()`
lanes are `StuckLane`. `newlyStuck(...).now` is a `BTreeSet`, fed back as a `HashSet`.

Differential (diff/fleet_status.ts): LANE_STATUS_ORDER 1, laneStatusWord 14, laneIsAttention 14, displayStatus 105,
newlyStuck 11 (`now` sorted), laneRollup 19.

TS oddity: record lookups on prototype keys (`LANE_STATUS_WORDS["constructor"]`, `"__proto__"`, `"toString"`) return
inherited values, so a lane with status "constructor" prints "1 function Object() { [native code] }". Excluded
from the differential; the port should print the raw status.
