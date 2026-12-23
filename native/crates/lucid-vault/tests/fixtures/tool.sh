#!/bin/sh
# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1

# Stands in for `security` or `secret-tool` through a symbolic link: runs the file `script` beside the link.
# A test must not run a file it just wrote (another test's fork may still hold it open for writing).
HERE=$(dirname "$0")
. "$HERE/script"
