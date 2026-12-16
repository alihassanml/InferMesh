#!/bin/sh
# Usage: examples/chat.sh MODEL "question"
curl -N http://127.0.0.1:8080/v1/chat/completions \
  -H 'content-type: application/json' \
  -d "{\"model\":\"${1:-echo}\",\"stream\":true,\"messages\":[{\"role\":\"user\",\"content\":\"${2:-hello}\"}]}"
