# lucid-session Rust API (contract between Test and Impl)

Tests in `tests/` compile against exactly this. Impl may add items, never rename or re-type these. Deviations: message Test via the lead.

## Conventions

- JSON-ish inputs (`rawInput`, tool updates, ACP updates) are `serde_json::Value` (dependency `serde_json` with `preserve_order`; reason: parsing/printing JSON lines, no std equivalent).
- Caps (`slice(0, n)`) count UTF-16 code units like JS and never split a surrogate pair. Fixtures avoid lone surrogates.
- JS `number` is `f64` (timestamps, counts read from JSON), JS array index/len is `usize`.
- Optional string args are `Option<&str>`; JS `null`/`undefined` both map to `None`.
- Wall-clock ISO stamps (`at`) are written by hand-rolled UTC formatting (no chrono).
- All `*_in(dir)` variants exist so tests never touch HOME or process env except `LUCID_STEPS_DIR` (session_steps, tests serialize on a mutex).

## ailoc_read
```rust
pub fn ailoc_log_path() -> Option<PathBuf>;                     // $HOME/.omp/lucid-ailoc.jsonl (USERPROFILE fallback)
pub struct AiLocSample { pub id:String, pub ts:f64, pub model:String, pub identity:String, pub identity_source:String,
  pub repo:String, pub file_path:Option<String>, pub tool:String, pub added:f64, pub removed:f64, pub session_id:Option<String> } // Clone, Debug, PartialEq
pub struct AiLocTotals { pub added:f64, pub removed:f64, pub edits:usize, pub models:usize, pub repos:usize }
pub struct AiLocByModel { pub model:String, pub added:f64, pub removed:f64, pub edits:usize }
pub struct AiLocRow { pub model:String, pub repo:String, pub identity:String, pub identity_source:String, pub edits:usize, pub added:f64, pub removed:f64 }
pub struct AiLocSummary { pub totals:AiLocTotals, pub by_model:Vec<AiLocByModel>, pub rows:Vec<AiLocRow>, pub identities:Vec<String>, pub generated_at:String } // all Clone, Debug, PartialEq
pub fn read_ailoc_samples(log_path: Option<&Path>) -> Vec<AiLocSample>;
pub fn aggregate_ailoc(samples:&[AiLocSample], now:&str) -> Option<AiLocSummary>;
```
Ledger lines use camelCase keys (`identitySource`, `filePath`, `sessionId`), as the TS.

## chat_bg
```rust
pub enum ChatBgMode { Off, Ambient, Flashlight }          // as_str() -> "off"|"ambient"|"flashlight"; Copy, Debug, PartialEq
pub struct ChatBg { pub image:String, pub mode:ChatBgMode, pub opacity:f64 }   // Clone, Debug, PartialEq
pub struct ChatBgPatch { pub image:Option<String>, pub mode:Option<String>, pub opacity:Option<f64> } // Default
pub struct SaveResult { pub ok:bool, pub error:Option<String>, pub data:Option<ChatBg> }
pub fn chat_bg_dir() -> Option<PathBuf>;                        // $HOME/.omp
pub fn load_chat_bg() -> ChatBg;                          // = load_chat_bg_in(&chat_bg_dir())
pub fn save_chat_bg(patch:&ChatBgPatch) -> SaveResult;
pub fn load_chat_bg_in(dir:&Path) -> ChatBg;              // file dir/lucid-chatbg.json
pub fn save_chat_bg_in(dir:&Path, patch:&ChatBgPatch) -> SaveResult;
pub const MAX_DATAURL: usize;                             // 12*1024*1024
```
File content: `{"image":..,"mode":..,"opacity":..}`. Unknown `mode` strings and `opacity` outside (0,1] (and NaN) normalize to off / 0.25.

## chat_gate
```rust
pub struct ChatGate;                                      // Default, Send+Sync, all methods &self
impl ChatGate { pub fn new()->Self; pub fn active(&self)->bool; pub fn begin(&self); pub fn end(&self);
  pub fn when_idle(&self);                                // BLOCKS the calling thread until no chat turn is active (returns at once when idle)
}
```
`end()` releases every waiter; no-op when idle.

## chat_stream
Bun `Response`/`AbortSignal`/timers are not ported. Ported: framing, heartbeat rule, failure path.
```rust
pub const HEARTBEAT_IDLE_MS: u64 = 15_000; pub const HEARTBEAT_CHECK_MS: u64 = 1_000;
pub struct NdjsonStream<W: std::io::Write>;
impl<W: Write> NdjsonStream<W> {
  pub fn new(writer:W, now_ms:u64)->Self;
  pub fn emit(&mut self, event:&Value, now_ms:u64);       // writes `json\n`; no-op once closed; a write error closes
  pub fn tick(&mut self, now_ms:u64);                     // emits {"type":"ping"} when now-last_send >= HEARTBEAT_IDLE_MS
  pub fn fail(&mut self, label:&str, error:&dyn std::fmt::Display, now_ms:u64); // eprintln!("[chat-stream] {label} callback failed: {error}") once; emits {"type":"error","message":"The chat stream failed."} then {"type":"done"}; closes. The error text never reaches the stream
  pub fn close(&mut self); pub fn is_open(&self)->bool; pub fn into_inner(self)->W;
}
pub fn encode_event(event:&Value)->Vec<u8>;               // compact JSON + "\n"
```

## preamble
```rust
#[derive(Default, Clone)] pub struct PreambleState { pub persona:Option<String>, pub skill:Option<String>, pub profile:String,
  pub design_invariants:Option<String>, pub spoken_reply:Option<String>, pub creator_mode:Option<String>,
  pub memory_recall:Option<String>, pub memory_recall_delivered:bool }
pub struct PreambleResult { pub preamble:String, pub memory_recall_delivered:bool }
pub fn build_user_turn_preamble(s:&PreambleState)->PreambleResult;   // empty string == absent (JS falsy)
```

## session_owner
```rust
pub fn lane_holds_session(status:&str)->bool;
pub struct OwnerLane { pub id:String, pub name:String, pub session_id:Option<String>, pub status:String }
pub struct MainState { pub session_id:Option<String>, pub busy:bool }
pub enum SessionLive { Main{busy:bool}, Spoke{lane_id:String, name:String, status:String} } // Clone, Debug, PartialEq
pub fn session_live(id:&str, main:&MainState, lanes:&[OwnerLane])->Option<SessionLive>;
pub fn with_live_state<S>(sessions:Vec<S>, id_of:impl Fn(&S)->&str, main:&MainState, lanes:&[OwnerLane])->Vec<(S, Option<SessionLive>)>;
```

## session_steps
```rust
pub const THINK_CAP:usize=20_000; pub const STEP_CAP:usize=400;
pub struct StepTool { pub name:String, pub detail:String }
pub struct StepFail { pub tool:String, pub reason:String, pub command:Option<String>, pub detail:Option<String> }
pub struct RestoredTurn { pub turn:u64, pub thinking:String, pub thinking_truncated:bool, pub tools:Vec<StepTool>, pub fails:Vec<StepFail> } // Clone, Debug, PartialEq
#[derive(Default)] pub struct StepEventLike { pub event_type:String, pub text:Option<String>, pub name:Option<String>, pub detail:Option<String>,
  pub tool:Option<String>, pub reason:Option<String>, pub command:Option<String>, pub quarantined:Option<bool> }
pub fn fold_steps<S:AsRef<str>>(lines:&[S])->Vec<RestoredTurn>;
pub fn begin_step_turn(sid:Option<&str>); pub fn end_step_turn(sid:Option<&str>);
pub fn sync_step_turns(sid:Option<&str>, user_count:f64);
pub fn note_step_event(sid:Option<&str>, e:&StepEventLike);
pub fn read_turn_steps(sid:Option<&str>)->Vec<RestoredTurn>;
pub fn delete_steps(sid:Option<&str>);
pub fn reset_steps_for_test();
```
Dir: env `LUCID_STEPS_DIR` else `$HOME/.omp/lucid-steps`; state is process-global (Mutex).

## subagent_activity
```rust
pub trait SubagentIo { fn exists(&self,p:&str)->bool; fn read_text(&self,p:&str)->std::io::Result<String>; fn list(&self,dir:&str)->std::io::Result<Vec<String>>; fn mtime(&self,p:&str)->f64; fn size(&self,p:&str)->u64; }
pub struct RealIo;                                         // impl SubagentIo over std::fs
#[derive(Clone,Copy,Debug,PartialEq)] pub enum StepKind { Thinking, Tool, Text }   // as_str() -> "thinking"|"tool"|"text"
pub struct SubagentStep { pub kind:StepKind, pub tool:Option<String>, pub label:String }
pub struct SubagentRun { pub name:String, pub done:bool, pub last_at:f64, pub started_at:f64, pub ended_at:f64, pub assignment:String, pub model:Option<String>, pub tools:usize, pub steps:Vec<SubagentStep> }
pub struct ParsedTranscript { pub assignment:String, pub model:Option<String>, pub tools:usize, pub steps:Vec<SubagentStep> }
pub struct Pulse { pub last_write_at:f64, pub live:usize }
pub const STEP_CAP:usize=12;
pub fn subagent_artifacts_dir(session_file:Option<&str>)->Option<String>;
pub fn parse_subagent_transcript(jsonl:&str, max_steps:usize)->ParsedTranscript;
pub fn transcript_started_at(jsonl:&str)->f64;
pub fn subagent_pulse(session_file:Option<&str>, since:f64, io:&dyn SubagentIo)->Pulse;
pub fn list_subagent_runs(session_file:Option<&str>, io:&dyn SubagentIo)->Vec<SubagentRun>;
pub fn read_subagent_result(session_file:Option<&str>, name:&str, max_chars:usize, io:&dyn SubagentIo)->Option<String>;
```
Paths are joined with `/` (`format!("{dir}/{f}")`). Run order: byte-wise by name (TS uses localeCompare; fixtures use one case).

## tool_code
```rust
pub struct ToolCode { pub path:String, pub content:Option<String>, pub old_text:Option<String>, pub new_text:Option<String>, pub patch:Option<String> } // Clone, Debug, PartialEq, Default
pub const TOOL_CODE_CAP:usize = 64*1024;
pub fn tool_code(u:&Value, resolve_path:&dyn Fn(&str)->String, cap:usize)->Option<ToolCode>;  // u: {kind,title,rawInput,input}
```

## tool_failure (all take `&Value`)
```rust
pub struct ToolFailure { pub did_run:bool, pub reason:String }  // Debug, PartialEq
pub fn tool_failure_message(u:&Value)->String; pub fn tool_failure_detail(u:&Value)->String;
pub fn tool_failure_command(u:&Value)->String; pub fn tool_failure_reason(u:&Value)->ToolFailure;
```

## tool_input
```rust
pub const TOOL_INPUT_CAP:usize=4096;
pub fn tool_input(u:&Value, cap:usize)->Option<String>; pub fn tool_intent(u:&Value)->Option<String>;
```
BigInt and cyclic inputs do not exist in `Value`: those TS cases are not portable (PORTING.md).

## turn_pending
```rust
pub struct PendingCall { pub label:String, pub started_at:f64 }          // Clone, Debug, PartialEq
pub struct PendingView { pub label:String, pub elapsed_ms:f64 }          // Clone, Debug, PartialEq
pub struct TaskCallItem { pub agent:String, pub name:String, pub task:String } // Clone, Debug, PartialEq
#[derive(Default)] pub struct OpenCalls;  // insertion-ordered map: len(), is_empty(), contains(&str)->bool, get(&str)->Option<&PendingCall>, insert(String,PendingCall)
pub fn parse_task_call(raw_input:&Value)->Option<Vec<TaskCallItem>>;     // Value::Null == undefined
pub fn pending_label(u:&Value)->String;                                   // u: {title,kind,rawInput}
pub fn track_tool_call(open:&mut OpenCalls, u:&Value, now:f64);
pub fn settle_tool_call(open:&mut OpenCalls, u:&Value);
pub fn pending_snapshot(open:&OpenCalls, now:f64, cap:usize)->Vec<PendingView>;  // TS default cap is 6: pass 6
```

## turn_recovery
```rust
pub trait TurnEventData: Clone { fn event_type(&self)->&str; fn id(&self)->Option<&str>; }
pub struct TurnStatus { pub turn_id:String, pub session_id:Option<String>, pub started_at:u64, pub running:bool }   // Clone, Debug, PartialEq
pub struct TurnSnapshot { pub turn_id:String, pub session_id:Option<String>, pub started_at:u64, pub running:bool, pub prompt:String, pub text:String, pub pending:Vec<PendingView> } // Clone, Debug, PartialEq
#[derive(Default, Clone, Debug, PartialEq)] pub struct TurnEnd { pub model:Option<String>, pub usage_limit:Option<bool> }
#[derive(Clone, Debug, PartialEq)] pub enum TurnEvent<E> { Live(E), Snapshot(TurnSnapshot), Done{ text:String, end:TurnEnd } }
pub type Observer<E> = Box<dyn FnMut(&TurnEvent<E>)->Result<(),()>>;   // Err = the consumer threw: observer is removed
#[derive(Clone, Debug)] pub struct Attachment { pub attached:bool, pub running:bool, pub id:u64 }
pub struct LiveTurn<E>;  // pub fields: turn_id:String, started_at:u64, prompt:String, request_id:Option<String>, text:String, session_id:Option<String>
impl<E:TurnEventData> LiveTurn<E> {
  pub fn new(prompt:&str, session_id:Option<&str>, pending:Box<dyn Fn()->Vec<PendingView>>, request_id:Option<&str>)->Self;
  pub fn running(&self)->bool; pub fn status(&self)->TurnStatus;
  pub fn matches(&self, turn_id:Option<&str>, request_id:Option<&str>)->bool;
  pub fn snapshot(&self)->TurnSnapshot; pub fn subscriber_count(&self)->usize;
  pub fn attach(&mut self, observer:Observer<E>)->Attachment; pub fn detach(&mut self, a:&Attachment);
  pub fn emit(&mut self, e:E); pub fn resolve_permission(&mut self, id:&str); pub fn finish(&mut self, end:Option<TurnEnd>);
}
pub fn snowflake_next()->String;                           // unique, time-ordered, non-empty; used by ailoc_log too
```
`AbortSignal` wiring and `ended` promise are not ported (no async); `detach` is the abort path. Event type "permission" with an id is replayed to late attachers until resolved.

## ailoc_log
```rust
pub struct AiLocCapture { pub model:String, pub identity:String, pub identity_source:String, pub repo:String, pub file_path:Option<String>, pub tool:String, pub added:f64, pub removed:f64, pub session_id:Option<String> } // Default
pub fn is_internal_uri(p:&str)->bool;
pub fn record_ailoc(c:&AiLocCapture, log_path:Option<&Path>)->Option<AiLocSample>;
```
