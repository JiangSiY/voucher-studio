#!/bin/bash
# usage: ./cmd.sh <cmd-name> <json-file-or-empty>
body="${2:-/tmp/t123/empty.json}"
curl -s -b /tmp/t123/cookies.txt -c /tmp/t123/cookies.txt -X POST "http://127.0.0.1:8867/api/cmd/$1" -H 'content-type: application/json' --data-binary @"$body" -w "\n[http=%{http_code}]\n"
