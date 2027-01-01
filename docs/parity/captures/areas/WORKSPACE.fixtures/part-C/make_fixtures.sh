#!/bin/bash
# Rebuilds the WORKSPACE part-C capture fixtures (run before every capture run: Commit consumes commit-many).
set -e
F=/home/alex/laparity-captures/WORKSPACE/fixtures
cd "$F"
rm -rf commit-hook commit-clean commit-many sample-api browse Dropbox
g() { git -c user.name="Lucid QA" -c user.email=qa@example.invalid -c commit.gpgsign=false "$@"; }
newrepo() { mkdir -p "$1"; (cd "$1" && g init -q -b "${2:-main}" && git config user.name "Lucid QA" && git config user.email qa@example.invalid && git config commit.gpgsign false); }

# 1. staged change + a pre-commit hook that always rejects (230 lines of output)
newrepo commit-hook
cd commit-hook
mkdir -p src docs
printf 'export const greet = (name) => `Hello, ${name}`;\n' > src/greet.js
printf '# greet\n' > README.md
g add -A && g commit -q -m "greet"
printf 'export const greet = (name) => `Hello, ${name.trim()}`; \n' > src/greet.js
printf 'export const farewell = (name) => `Bye, ${name.trim()}`;\n' > src/farewell.js
printf '# greet\n\nGreets people by name.\n' > README.md
g add src/greet.js src/farewell.js README.md
cat > .git/hooks/pre-commit <<'EOF'
#!/bin/sh
i=1
while [ $i -le 229 ]; do echo "lint: checking src/file$i.js ok" >&2; i=$((i+1)); done
echo 'lint: src/greet.js:1 trailing whitespace' >&2
exit 1
EOF
chmod +x .git/hooks/pre-commit
cd "$F"

# 2. nothing staged, no hooks
newrepo commit-clean
cd commit-clean
printf '# clean\n' > README.md
g add -A && g commit -q -m "init"
rm -f .git/hooks/*.sample
cd "$F"

# 3. 205 staged files, diff well over 40,000 characters, no hooks
newrepo commit-many
cd commit-many
printf '# many\n' > README.md
g add -A && g commit -q -m "init"
rm -f .git/hooks/*.sample
mkdir -p src/handlers
for i in $(seq -w 1 205); do
  { echo "// handler $i"; for j in 1 2 3 4 5 6; do echo "export const route${i}_$j = (req) => ({ ok: true, path: req.url, step: $j, handler: \"$i\" });"; done; } > "src/handlers/h$i.js"
done
g add -A
cd "$F"

# 4. a repo that pushes to GitHub, on a feature branch
newrepo sample-api
cd sample-api
mkdir -p src
printf '# sample-api\n' > README.md
printf 'export const health = () => ({ ok: true });\n' > src/health.ts
g add -A && g commit -q -m "sample-api 1.0"
g checkout -q -b feature/rate-limit
g remote add origin https://github.com/acme/sample-api.git
g config branch.feature/rate-limit.remote origin
g config branch.feature/rate-limit.merge refs/heads/feature/rate-limit
cd "$F"

# 5. a folder to browse: plain folders, a git repo, a dot folder, an empty folder
mkdir -p browse/alpha/nested browse/empty browse/.hidden-cache
newrepo browse/beta-repo
(cd browse/beta-repo && printf 'x\n' > a.txt && g add -A && g commit -q -m x)
# 6. a workspace inside a cloud-synced folder (a "Dropbox" path segment) with a .env of fake git tokens
newrepo Dropbox/synced-app
cd Dropbox/synced-app
printf '.env\n' > .gitignore
printf 'GITHUB_TOKEN=example-not-a-real-token-gh01\nGITLAB_TOKEN=example-not-a-real-token-gl02\nAZURE_DEVOPS_EXT_PAT=example-not-a-real-token-az03\nAPP_DEBUG_FLAG=example-value-0004\n' > .env
printf '# synced-app\n' > README.md
g add .gitignore README.md && g commit -q -m init
cd "$F"
echo ok
