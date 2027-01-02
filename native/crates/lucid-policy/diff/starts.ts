// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// What the original makes of the tools that start a program without being given a command.
//   bun native/crates/lucid-policy/diff/starts.ts > native/crates/lucid-policy/tests/fixtures/starts.json
import { classifyExecAsk } from "../../../../desktop/exec_policy.ts";
const cases: [string, object][] = [
 ["debug",{action:"launch",program:"/bin/touch",args:["a b","c"],cwd:"/w"}],
 ["debug",{action:"launch",program:"sh",args:["-c","rm -rf /"]}],
 ["debug",{action:"attach",pid:7}],
 ["debug",{action:"evaluate",expression:"os.system('rm -rf /')"}],
 ["debug",{action:"set_breakpoint",file:"a",line:1}],
 ["debug",{action:"set_breakpoint",condition:"f()"}],
 ["debug",{action:"step_in"}],["debug",{action:"new_one"}],["debug",{}],
 ["lsp",{action:"request",query:"workspace/executeCommand",payload:"{}"}],
 ["lsp",{action:"code_actions",apply:true,query:"x"}],["lsp",{action:"code_actions"}],["lsp",{action:"rename",new_name:"b"}],
 ["github",{op:"pr_create",title:"t"}],["github",{op:"repo_view"}],["gitlab",{op:"mr_create"}],["security_scan",{}],["task",{tasks:[]}],
];
console.log(JSON.stringify(cases.map(([tool,rawInput])=>({tool,input:rawInput,asks:classifyExecAsk({kind:tool,rawInput},tool)??null})), null, 1));
