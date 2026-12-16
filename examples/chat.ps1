# Usage: .\examples\chat.ps1 -Model MODEL -Question "question"
param([string]$Model = "echo", [string]$Question = "hello")
$body = @{ model = $Model; messages = @(@{ role = "user"; content = $Question }) } | ConvertTo-Json -Depth 5
Invoke-RestMethod http://127.0.0.1:8080/v1/chat/completions -Method Post -ContentType "application/json" -Body $body
