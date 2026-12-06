# Azure Automation runbook (PowerShell) for a Hybrid Runbook Worker on the machine running LUCID.
# Run it as the LUCID user (worker run-as). Link it to an Automation schedule two minutes before the job's time.
& "lucid" job wake REPLACE_JOB_ID --trigger azure --nonce REPLACE_NONCE
if ($LASTEXITCODE -ne 0) { throw "lucid job wake exited $LASTEXITCODE" }
