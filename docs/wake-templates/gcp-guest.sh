#!/bin/sh
# Google Cloud: deliver with an OS Config guest policy or a Pub/Sub pull subscriber on the VM, triggered by
# a Cloud Scheduler job two minutes before the job's time. Runs as the LUCID user.
exec sudo -u "$LUCID_USER" lucid job wake REPLACE_JOB_ID --trigger gcp --nonce REPLACE_NONCE
