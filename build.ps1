# build.ps1

$ErrorActionPreference = "Stop"

$mainPublishPath = "NVCP_Avalonia/bin/Release/net6.0-windows/publish"
$helperPublishPath = "ColorApplier/bin/Release/net6.0-windows/publish"
$helperBuildPath = "ColorApplier/bin/Release/net6.0-windows/win-x64"

Write-Host "Cleaning previous build outputs..."
Remove-Item -Recurse -Force $mainPublishPath -ErrorAction SilentlyContinue
Remove-Item -Recurse -Force $helperPublishPath -ErrorAction SilentlyContinue
Remove-Item -Recurse -Force $helperBuildPath -ErrorAction SilentlyContinue

Write-Host "Publishing the main application (NVIDIA Profile Toggler)..."
dotnet publish "NVCP_Avalonia/NVCP_Avalonia.csproj" -r win-x64 -c Release -p:PublishSingleFile=true -p:SelfContained=true -o $mainPublishPath

Write-Host "Publishing the helper application (ColorApplier)..."
dotnet publish "ColorApplier/ColorApplier.csproj" -r win-x64 -c Release -p:SelfContained=true -o $helperPublishPath

$destPath = Join-Path $mainPublishPath "ColorApplier"
Write-Host "Creating destination directory: $destPath"
New-Item -ItemType Directory -Force -Path $destPath

$sourcePath = Join-Path $helperPublishPath "*"
Write-Host "Copying ColorApplier files from: $sourcePath"
Copy-Item -Recurse -Force -Path $sourcePath -Destination $destPath

Write-Host ""
Write-Host "----------------------------------" -ForegroundColor Green
Write-Host "Build complete!" -ForegroundColor Green
Write-Host "The application is located at: NVCP_Avalonia/bin/Release/net6.0-windows/publish/" -ForegroundColor Green
Write-Host "----------------------------------" -ForegroundColor Green
Write-Host ""
