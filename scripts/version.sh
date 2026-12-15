#!/bin/bash
# VERSION at the repository root is the single source of truth.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
tr -d '[:space:]' < "$ROOT/VERSION"
echo
