import {
  GIT_CRED_LEGACY_REF,
  GIT_CRED_PREFIX,
  gitAuthHint,
  gitCredRef,
  gitEnvNameFromRef,
  gitHostSlug,
  gitTokenEnvName,
  parseGitRemote,
  providerLabel,
  type GitProvider,
} from "../../../../../desktop/git_url.ts";

const REMOTES = [
  "https://github.com/acme/widgets.git",
  "https://gitlab.com/group/sub/thing",
  "https://dev.azure.com/org/project/_git/repo",
  "https://acme.visualstudio.com/proj/_git/repo",
  "https://GitHub.com/A/B?tab=readme#x",
  "HTTPS://GITHUB.COM/Acme/Widgets.GIT",
  "http://example.org/a/b",
  "https://github.com:8443/acme/widgets",
  "https://someone:ghp_secrettoken@github.com/acme/widgets.git",
  "https://a@b@github.com/x/y",
  "https://github.com/",
  "https://github.com",
  "https://github.com/acme/",
  "https://github.com//acme//widgets.git//",
  "https://github.com/acme/.git",
  "https://github.com/acme/w.git.git",
  "https://github.com/acme/w?x=1/2",
  "https://github.com/acme/w\nmore",
  "https://github.com/acme/w#frag/more",
  "https://bitbucket.org/team/app.git",
  "https://x.bitbucket.org/team/app.git",
  "https://code.internal.example/team/app.git",
  "https://gitlab.mycorp.com/team/app.git",
  "https://github.mycorp.com/team/app.git",
  "https://notgithub.com/a/b",
  "https://gitlab.github.io/a/b",
  "https://ssh.dev.azure.com/a/b",
  "https://café.example/a/b",
  "https://github.com/ünï/cödé.git",
  "git@github.com:acme/widgets.git",
  "GIT@GitHub.COM:acme/widgets.git",
  "github.com:acme/widgets",
  "git@github.com:22:acme/widgets",
  "git@github.com:/abs/path",
  "git@localhost:repo.git",
  "localhost:repo.git",
  "ssh://git@ssh.dev.azure.com/v3/org/project/repo",
  "ssh://git@gitlab.example.com:2222/team/app.git",
  "SSH://GIT@HOST.EXAMPLE/a/b",
  "ssh://host/repo",
  "C:\\Users\\me\\src\\repo",
  "D:/work/repo",
  "/home/me/src/repo",
  "./relative/repo",
  "",
  "   ",
  "\t https://github.com/a/b \n",
  "\u00a0https://github.com/a/b\u00a0",
  "just some words",
  "ftp://github.com/a/b",
  "file:///home/me/repo",
];

const HOSTS = [
  "github.com",
  "dev.azure.com",
  "gitlab.my-corp.example",
  "ssh.dev.azure.com",
  "",
  "...",
  "GitHub.COM",
  "__a__b__",
  "a" + ".b".repeat(60),
  "x".repeat(99) + ".yz",
  "x".repeat(150),
  "café.example",
  "İstanbul.example",
  "\u212Aelvin.example",
  "host:8080",
  "-_-",
];

const REFS = [
  "git_pat_github_com",
  "git_pat",
  "git_pat_",
  "figma_token",
  "git_pat_GitHub-Com",
  "git_pat_dev_azure_com",
  "git_pat_..",
  "git_pat_é",
  "GIT_PAT_github_com",
  "",
  "git_pat___",
  "git_pat_İ",
  "xgit_pat_a",
];

const PROVIDERS: GitProvider[] = ["github", "gitlab", "azure", "bitbucket", "other"];

const AUTH_HINT_REMOTES = [
  "git@github.com:a/b.git",
  "ssh://git@gitlab.com/a/b",
  "https://github.com/a/b",
  "https://gitlab.com/a/b",
  "https://dev.azure.com/o/p/_git/r",
  "https://acme.visualstudio.com/p/_git/r",
  "https://bitbucket.org/a/b",
  "https://code.internal.example/a/b",
  "http://GIT.Example.ORG:8080/a/b",
  "https://github.example.org/a/b",
];

export function cases(): unknown {
  const out: { fn: string; input: unknown; output: unknown }[] = [];
  for (const input of REMOTES) out.push({ fn: "parseGitRemote", input, output: parseGitRemote(input) });
  for (const input of HOSTS) {
    out.push({ fn: "gitHostSlug", input, output: gitHostSlug(input) });
    out.push({ fn: "gitCredRef", input, output: gitCredRef(input) });
    out.push({ fn: "gitTokenEnvName", input, output: gitTokenEnvName(input) });
  }
  for (const input of REFS) out.push({ fn: "gitEnvNameFromRef", input, output: gitEnvNameFromRef(input) });
  for (const input of PROVIDERS) out.push({ fn: "providerLabel", input, output: providerLabel(input) });
  for (const input of AUTH_HINT_REMOTES) out.push({ fn: "gitAuthHint", input, output: gitAuthHint(parseGitRemote(input)!) });
  out.push({ fn: "constants", input: null, output: { GIT_CRED_PREFIX, GIT_CRED_LEGACY_REF } });
  return out;
}
