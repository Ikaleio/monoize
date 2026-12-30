#!/usr/bin/env bash
# A cancelled job alone is not evidence of runner exhaustion. Require both
# the absence of an assignment and GitHub's explicit provisioning failure.
set -euo pipefail

repo="repos/$GITHUB_REPOSITORY"
jobs="$repo/actions/runs/$GITHUB_RUN_ID/attempts/$GITHUB_RUN_ATTEMPT/jobs"
id=$(gh api --paginate "$jobs?per_page=100" | jq -ser '
  [.[].jobs[] | select(.name | test("(^| / )Install and update macos-arm64$"))]
  | select(length == 1) | .[0]
  | select(.status == "completed" and .conclusion == "cancelled"
      and .runner_id == 0 and .runner_name == "" and .runner_group_id == 0
      and .steps == []) | .id')
gh api "$repo/check-runs/$id/annotations" | jq -e '
  any(.[]; .message == "The job was not acquired by Runner of type hosted even after multiple attempts")' >/dev/null

message="GitHub could not assign a macOS runner. The Linux-built DMG passed cross-compilation and Clippy, but its installation test did not run."
echo "::warning::$message"
echo "**Warning:** $message [Unassigned job]($GITHUB_SERVER_URL/$GITHUB_REPOSITORY/actions/runs/$GITHUB_RUN_ID/job/$id)" >> "$GITHUB_STEP_SUMMARY"
echo 'unassigned=true' >> "$GITHUB_OUTPUT"
