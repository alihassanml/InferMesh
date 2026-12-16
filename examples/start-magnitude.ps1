# Starts InferMesh in front of Magnitude.
# Usage: .\examples\start-magnitude.ps1                     (asks which model)
#        .\examples\start-magnitude.ps1 -Model NAME -Policy workload-aware
param(
    [string]$Model = "",
    [string]$Url = "http://127.0.0.1:10100/inference",
    [string]$Policy = "least-in-flight"
)
$ErrorActionPreference = "Stop"
Set-Location (Split-Path $PSScriptRoot -Parent)

if (-not $Model) {
    try { $models = @((Invoke-RestMethod "$Url/v1/models").data.id) }
    catch { Write-Host "Could not reach Magnitude at $Url. Is it running?"; exit 1 }
    if ($models.Count -eq 0) { Write-Host "Magnitude lists no models."; exit 1 }
    for ($i = 0; $i -lt $models.Count; $i++) { Write-Host "[$($i + 1)] $($models[$i])" }
    $choice = [int](Read-Host "Model number")
    if ($choice -lt 1 -or $choice -gt $models.Count) { Write-Host "No such number."; exit 1 }
    $Model = $models[$choice - 1]
}

$env:INFERMESH_BACKEND = "ollama"
$env:INFERMESH_BACKEND_URL = $Url
$env:INFERMESH_MODEL = $Model
$env:INFERMESH_POLICY = $Policy
# Long enough for requests to wait their turn during a speed test.
$env:INFERMESH_QUEUE_WAIT_SECS = "300"

Write-Host "When it says it is listening, open http://127.0.0.1:8080 in your browser."
cargo run --release --bin infermesh
