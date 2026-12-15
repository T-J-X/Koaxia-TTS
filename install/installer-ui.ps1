<#
.SYNOPSIS
  True Kafka TTS by TJX - Graphical Installer (Windows 11 Dark Glass WPF).
  Shares the Kafka Glass kit with helper-ui.ps1 and download-ui.ps1: full-bleed 16:9
  Kafka artwork, animated orbital rings, frosted glass setup cards, live multi-source
  install console (install, server, qwen, bridge and app logs with in-place CR progress),
  confirm-on-close protection, and clear done/failed states.
#>
[CmdletBinding()]
param(
    [string]$InstallDir = (Join-Path $env:ProgramFiles 'KafkaTTS'),
    [string]$PlayerName = '',
    [string]$VoiceName = 'Spoken Players Kafka',
    [switch]$FastUpdate,
    [switch]$PreviewOnly
)

$ErrorActionPreference = 'Stop'

function Write-FatalInstallerError([string]$Message) {
    # Only once common.ps1 is loaded: its Write-UserFile never writes through a link in the player's folder
    try {
        if (Get-Command Write-UserFile -ErrorAction SilentlyContinue) {
            [void](Write-UserFile (Join-Path (Join-Path $env:LOCALAPPDATA 'KafkaTTS') 'installer-error.log') $Message)
        }
    } catch { }
    if (-not $env:KAFKA_UI_SHOT) {
        try {
            Add-Type -AssemblyName PresentationFramework -ErrorAction SilentlyContinue
            [Windows.MessageBox]::Show("True Kafka TTS installer could not start:`n`n$Message", 'True Kafka TTS by TJX', [Windows.MessageBoxButton]::OK, [Windows.MessageBoxImage]::Error) | Out-Null
        } catch { }
    }
}

try {

. (Join-Path $PSScriptRoot 'common.ps1')

if (-not $PreviewOnly) {
    Assert-Admin
}

Add-Type -AssemblyName PresentationFramework, PresentationCore, WindowsBase, System.Windows.Forms
try {
    Add-Type -Namespace KafkaInstShell -Name AppId -MemberDefinition @'
[DllImport("shell32.dll", CharSet = CharSet.Unicode)]
public static extern int SetCurrentProcessExplicitAppUserModelID(string AppID);
'@ -ErrorAction SilentlyContinue
    [KafkaInstShell.AppId]::SetCurrentProcessExplicitAppUserModelID('TJX.TrueKafkaTTS.Installer') | Out-Null
} catch { }

$Kit = Split-Path $PSScriptRoot -Parent
$Assets = Join-Path $PSScriptRoot 'assets'
$LogoPath = Join-Path $Assets 'tjx_logo.png'
$AvatarPath = Join-Path $Assets 'kafka_avatar.png'
$FontsDir = Join-Path $Assets 'fonts'
$FontUri = if (Test-Path -LiteralPath $FontsDir) { (New-Object Uri(($FontsDir.TrimEnd('\') + '\'))).AbsoluteUri } else { '' }
$DisplayFontSpec = if ($FontUri) { "$FontUri#Exo 2, Exo 2, Segoe UI Variable Display, Segoe UI" } else { 'Exo 2, Segoe UI Variable Display, Segoe UI' }
$MonoFontSpec    = if ($FontUri) { "$FontUri#JetBrains Mono, JetBrains Mono, Cascadia Code, Consolas" } else { 'JetBrains Mono, Cascadia Code, Consolas' }

# Pre-flight hardware + WoW Spoken Players addon telemetry (fast, read-only)
$gpus = @(Get-NvidiaGpus)
$gpuText = if ($gpus.Count -gt 0) {
    $f = @($gpus[0].Split(',') | ForEach-Object { $_.Trim() })
    $mib = 0.0
    if ($f.Count -ge 3 -and [double]::TryParse($f[2], [ref]$mib) -and $mib -gt 0) {
        "$($f[0]) ($([Math]::Round($mib / 1024, 1)) GB VRAM)"
    } else { $gpus[0] }
} else { 'No NVIDIA GPU detected (requires RTX 20-series+)' }

$drive = [IO.Path]::GetPathRoot($InstallDir)
$freeGB = try { [Math]::Floor((New-Object IO.DriveInfo $drive).AvailableFreeSpace / 1GB) } catch { 0 }
$existingInstall = Test-Path (Join-Path $InstallDir 'server\kafka_server.py')
$hasOfflineKit = Test-Path (Join-Path $Kit 'wheels\torch-*.whl')
$savedPlayer = Get-RegValue 'HKCU:\SOFTWARE\KafkaTTS' 'PlayerName'
if (-not $savedPlayer) { $savedPlayer = Get-RegValue $SettingsKey 'PlayerName' }
if ($savedPlayer -and -not $PSBoundParameters.ContainsKey('PlayerName')) { $PlayerName = "$savedPlayer" }
$modeText = if ($FastUpdate -and $existingInstall) { 'FAST UPDATE' } elseif ($existingInstall) { 'UPGRADE READY' } else { 'FRESH INSTALL' }
$sourceText = if ($FastUpdate -and $existingInstall) { 'Fast update (keeps model & Python)' } elseif ($hasOfflineKit) { 'All-in-one kit' } else { 'Online setup' }

function Find-WowAddonStatus {
    $wowRoots = New-Object System.Collections.Generic.List[string]
    foreach ($rk in @('HKLM:\SOFTWARE\WOW6432Node\Blizzard Entertainment\World of Warcraft', 'HKLM:\SOFTWARE\Blizzard Entertainment\World of Warcraft')) {
        try {
            $p = Get-RegValue $rk 'InstallPath'
            if ($p -and (Test-Path -LiteralPath $p)) {
                $norm = ("$p").TrimEnd('\')
                if ((Split-Path $norm -Leaf) -match '^_.*_$') { $norm = Split-Path $norm -Parent }
                if (-not $wowRoots.Contains($norm)) { [void]$wowRoots.Add($norm) }
            }
        } catch { }
    }
    foreach ($drv in @('C:', 'D:', 'E:', 'F:')) {
        foreach ($rel in @('Program Files (x86)\World of Warcraft', 'Program Files\World of Warcraft', 'World of Warcraft', 'Games\World of Warcraft', 'Battle.net\World of Warcraft')) {
            # Plain string join: Join-Path throws on a drive letter this PC does not have
            $cand = $drv + '\' + $rel
            if ((Test-Path -LiteralPath $cand) -and (-not $wowRoots.Contains($cand))) { [void]$wowRoots.Add($cand) }
        }
    }
    $wowFl = @(); $addFl = @()
    foreach ($r in $wowRoots) {
        foreach ($fl in @('_retail_', '_forever_', '_classic_', '_classic_era_', '_cata_', '_anniversary_')) {
            $d = Join-Path $r $fl
            if (-not (Test-Path -LiteralPath $d)) { continue }
            $lbl = $fl.Trim('_'); if ($wowFl -notcontains $lbl) { $wowFl += $lbl }
            $ad = Join-Path $d 'Interface\AddOns'
            if (Test-Path -LiteralPath $ad) {
                $hit = Get-ChildItem -LiteralPath $ad -Directory -ErrorAction SilentlyContinue | Where-Object { $_.Name -match 'Spoken.*Player|SpokenPlayers' } | Select-Object -First 1
                if ($hit -and ($addFl -notcontains $lbl)) { $addFl += $lbl }
            }
        }
    }
    if ($addFl.Count -gt 0) {
        return "Spoken Players addon already installed ($($addFl -join ', ')) - right next to WoW. Re-run this installer after any Voicepack update."
    } elseif ($wowFl.Count -gt 0) {
        return "WoW ($($wowFl -join ', ')) detected - install Spoken Players from CurseForge (Voicepack first if used), then restart WoW."
    }
    return "Works with WoW Spoken Players - Chat TTS (if you use the Voicepack, install it first; re-run this after Voicepack updates)."
}
$wowAddonHint = Find-WowAddonStatus

$xamlRaw = @'
<Window xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"
        xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml"
        Title="True Kafka TTS by TJX - Installer"
        Width="1224" Height="700"
        WindowStartupLocation="CenterScreen"
        WindowStyle="None"
        AllowsTransparency="True"
        Background="Transparent"
        ResizeMode="CanMinimize"
        UseLayoutRounding="True"
        SnapsToDevicePixels="True"
        TextOptions.TextFormattingMode="Display"
        TextOptions.TextRenderingMode="ClearType"
        RenderOptions.BitmapScalingMode="HighQuality"
        FontFamily="__MONO_FONT__">
  <Window.Resources>
    <FontFamily x:Key="DisplayFont">__DISPLAY_FONT__</FontFamily>
    <FontFamily x:Key="MonoFont">__MONO_FONT__</FontFamily>

    <!-- KIT:BEGIN  Kafka Glass kit. This block is byte-identical in helper-ui.ps1, installer-ui.ps1 and download-ui.ps1
         (install/tests/test_ui_design.py checks it). Change it in all three or not at all. -->
    <!-- Ink: four steps, light to faint. Text never uses another grey. -->
    <SolidColorBrush x:Key="KInkHi" Color="#F5F7FC"/>
    <SolidColorBrush x:Key="KInk" Color="#D5DCEB"/>
    <SolidColorBrush x:Key="KInkMuted" Color="#93A0BC"/>
    <SolidColorBrush x:Key="KInkFaint" Color="#64718F"/>
    <!-- Brand magenta is for the one primary action and for progress. Cyan means "this responds to you". -->
    <SolidColorBrush x:Key="KBrand" Color="#EC5AA8"/>
    <SolidColorBrush x:Key="KAccent" Color="#5EE1FF"/>
    <SolidColorBrush x:Key="KOk" Color="#4FD8A0"/>
    <SolidColorBrush x:Key="KWarn" Color="#F5B544"/>
    <SolidColorBrush x:Key="KBad" Color="#FF6B81"/>
    <LinearGradientBrush x:Key="KBrandFill" StartPoint="0,0" EndPoint="1,1">
      <GradientStop Color="#DB2F8C" Offset="0"/>
      <GradientStop Color="#8B3FE8" Offset="1"/>
    </LinearGradientBrush>
    <!-- Glass: one card surface, one raised surface, one inset well. Edges are white light only, never coloured. -->
    <LinearGradientBrush x:Key="KGlass" StartPoint="0,0" EndPoint="0,1">
      <GradientStop Color="#8F151D35" Offset="0"/>
      <GradientStop Color="#8F0D1427" Offset="1"/>
    </LinearGradientBrush>
    <LinearGradientBrush x:Key="KGlassRaised" StartPoint="0,0" EndPoint="0,1">
      <GradientStop Color="#A8222C4A" Offset="0"/>
      <GradientStop Color="#A8141C33" Offset="1"/>
    </LinearGradientBrush>
    <SolidColorBrush x:Key="KWell" Color="#B8070B16"/>
    <SolidColorBrush x:Key="KHairline" Color="#2EFFFFFF"/>
    <LinearGradientBrush x:Key="KEdge" StartPoint="0,0" EndPoint="0,1">
      <GradientStop Color="#5CFFFFFF" Offset="0"/>
      <GradientStop Color="#1FFFFFFF" Offset="0.4"/>
      <GradientStop Color="#14FFFFFF" Offset="1"/>
    </LinearGradientBrush>

    <Style x:Key="KCard" TargetType="Border">
      <Setter Property="Background" Value="{StaticResource KGlass}"/>
      <Setter Property="BorderBrush" Value="{StaticResource KEdge}"/>
      <Setter Property="BorderThickness" Value="1"/>
      <Setter Property="CornerRadius" Value="18"/>
      <Setter Property="SnapsToDevicePixels" Value="True"/>
    </Style>
    <Style x:Key="KWellCard" TargetType="Border">
      <Setter Property="Background" Value="{StaticResource KWell}"/>
      <Setter Property="BorderBrush" Value="#1FFFFFFF"/>
      <Setter Property="BorderThickness" Value="1"/>
      <Setter Property="CornerRadius" Value="12"/>
      <Setter Property="SnapsToDevicePixels" Value="True"/>
    </Style>

    <!-- Type: Exo 2 speaks for the app (titles, labels, buttons); JetBrains Mono carries sentences and data.
         Sizes come from one scale only: 10, 11, 12, 13, 15, 20, 26. -->
    <Style x:Key="KTextTitle" TargetType="TextBlock">
      <Setter Property="FontFamily" Value="{StaticResource DisplayFont}"/>
      <Setter Property="FontWeight" Value="Black"/>
      <Setter Property="FontSize" Value="26"/>
      <Setter Property="Foreground" Value="{StaticResource KInkHi}"/>
    </Style>
    <Style x:Key="KTextHeading" TargetType="TextBlock">
      <Setter Property="FontFamily" Value="{StaticResource DisplayFont}"/>
      <Setter Property="FontWeight" Value="ExtraBold"/>
      <Setter Property="FontSize" Value="15"/>
      <Setter Property="Foreground" Value="{StaticResource KInkHi}"/>
    </Style>
    <Style x:Key="KTextLabel" TargetType="TextBlock">
      <Setter Property="FontFamily" Value="{StaticResource DisplayFont}"/>
      <Setter Property="FontWeight" Value="Bold"/>
      <Setter Property="FontSize" Value="10"/>
      <Setter Property="Foreground" Value="{StaticResource KInkMuted}"/>
    </Style>
    <Style x:Key="KTextBody" TargetType="TextBlock">
      <Setter Property="FontSize" Value="12"/>
      <Setter Property="LineHeight" Value="18"/>
      <Setter Property="TextWrapping" Value="Wrap"/>
      <Setter Property="Foreground" Value="{StaticResource KInk}"/>
    </Style>
    <Style x:Key="KTextMeta" TargetType="TextBlock">
      <Setter Property="FontSize" Value="11"/>
      <Setter Property="Foreground" Value="{StaticResource KInkMuted}"/>
    </Style>

    <!-- Keyboard focus ring (Tab only, never on a mouse click): capsule for buttons, soft rectangle for fields. -->
    <Style x:Key="KFocusRing">
      <Setter Property="Control.Template">
        <Setter.Value>
          <ControlTemplate>
            <Border Margin="-3" CornerRadius="21" BorderBrush="#5EE1FF" BorderThickness="2" SnapsToDevicePixels="True"/>
          </ControlTemplate>
        </Setter.Value>
      </Setter>
    </Style>
    <Style x:Key="KFocusRingField">
      <Setter Property="Control.Template">
        <Setter.Value>
          <ControlTemplate>
            <Border Margin="-3" CornerRadius="15" BorderBrush="#5EE1FF" BorderThickness="2" SnapsToDevicePixels="True"/>
          </ControlTemplate>
        </Setter.Value>
      </Setter>
    </Style>

    <!-- Sheen: the kit's one moving light, a soft white band that crosses a surface at one angle, strength and speed.
         The primary button runs it once on hover; KSheenLayer runs it over a whole screen (the hero, the glass cards
         and their buttons catch the same light) once every KSheenEvery while the layer can be seen. No screen
         tunes its own: change these values and every sheen changes with them. -->
    <Point x:Key="KSheenFrom">0,0</Point>
    <Point x:Key="KSheenTo">1,0.35</Point>
    <Color x:Key="KSheenLight">#38FFFFFF</Color>
    <Color x:Key="KSheenClear">#00FFFFFF</Color>
    <Duration x:Key="KSheenPass">0:0:0.9</Duration>
    <Duration x:Key="KSheenEvery">0:0:14</Duration>
    <!-- The screen-wide sheen. It runs only while it is visible: a screen collapses it to stop it (when its window is
         hidden or minimised, or Windows' animations are off), and the light starts again with a pass when it shows.
         Its corners match the screens' glass shell (19). -->
    <Style x:Key="KSheenLayer" TargetType="ContentControl">
      <Setter Property="IsHitTestVisible" Value="False"/>
      <Setter Property="Focusable" Value="False"/>
      <Setter Property="IsTabStop" Value="False"/>
      <Setter Property="Template">
        <Setter.Value>
          <ControlTemplate TargetType="ContentControl">
            <Border x:Name="sheen" CornerRadius="19" IsHitTestVisible="False">
              <Border.Background>
                <LinearGradientBrush StartPoint="{StaticResource KSheenFrom}" EndPoint="{StaticResource KSheenTo}">
                  <GradientStop Color="{StaticResource KSheenClear}" Offset="-0.3"/>
                  <GradientStop Color="{StaticResource KSheenLight}" Offset="-0.15"/>
                  <GradientStop Color="{StaticResource KSheenClear}" Offset="0"/>
                </LinearGradientBrush>
              </Border.Background>
            </Border>
            <ControlTemplate.Triggers>
              <Trigger Property="IsVisible" Value="True">
                <Trigger.EnterActions>
                  <BeginStoryboard Name="sweep">
                    <Storyboard Duration="{StaticResource KSheenEvery}" RepeatBehavior="Forever">
                      <DoubleAnimation Storyboard.TargetName="sheen" Storyboard.TargetProperty="(Panel.Background).(GradientBrush.GradientStops)[0].(GradientStop.Offset)" From="-0.3" To="1" Duration="{StaticResource KSheenPass}"/>
                      <DoubleAnimation Storyboard.TargetName="sheen" Storyboard.TargetProperty="(Panel.Background).(GradientBrush.GradientStops)[1].(GradientStop.Offset)" From="-0.15" To="1.15" Duration="{StaticResource KSheenPass}"/>
                      <DoubleAnimation Storyboard.TargetName="sheen" Storyboard.TargetProperty="(Panel.Background).(GradientBrush.GradientStops)[2].(GradientStop.Offset)" From="0" To="1.3" Duration="{StaticResource KSheenPass}"/>
                    </Storyboard>
                  </BeginStoryboard>
                </Trigger.EnterActions>
                <Trigger.ExitActions>
                  <StopStoryboard BeginStoryboardName="sweep"/>
                </Trigger.ExitActions>
              </Trigger>
            </ControlTemplate.Triggers>
          </ControlTemplate>
        </Setter.Value>
      </Setter>
    </Style>

    <!-- Buttons. Every one has the same states: hover and press are a veil of the button's own text colour
         (matching the dark glass kit), press also sinks 3%, disabled fades, Tab shows the ring.
         KBtnPrimary: the one main action of a screen. KBtnGlass: other actions. KBtnGhost: quiet actions
         in a row or a card corner. KBtnChip: small presets. KBtnIcon / KBtnIconClose: round icon buttons. -->
    <Style x:Key="KBtnPrimary" TargetType="Button">
      <Setter Property="Height" Value="36"/>
      <Setter Property="Padding" Value="20,0"/>
      <Setter Property="Foreground" Value="#FFFFFF"/>
      <Setter Property="Background" Value="{StaticResource KBrandFill}"/>
      <Setter Property="FontFamily" Value="{StaticResource DisplayFont}"/>
      <Setter Property="FontWeight" Value="ExtraBold"/>
      <Setter Property="FontSize" Value="12"/>
      <Setter Property="Cursor" Value="Hand"/>
      <Setter Property="SnapsToDevicePixels" Value="True"/>
      <Setter Property="FocusVisualStyle" Value="{StaticResource KFocusRing}"/>
      <Setter Property="Template">
        <Setter.Value>
          <ControlTemplate TargetType="Button">
            <Grid x:Name="root" RenderTransformOrigin="0.5,0.5">
              <Border x:Name="lift" CornerRadius="18" Background="#8B3FE8" Opacity="0" Margin="8,10,8,-3" IsHitTestVisible="False">
                <Border.Effect>
                  <BlurEffect Radius="12"/>
                </Border.Effect>
              </Border>
              <Border CornerRadius="18" Background="{TemplateBinding Background}"/>
              <Border CornerRadius="18" IsHitTestVisible="False">
                <Border.Background>
                  <LinearGradientBrush StartPoint="0,0" EndPoint="0,1">
                    <GradientStop Color="#38FFFFFF" Offset="0"/>
                    <GradientStop Color="#00FFFFFF" Offset="0.6"/>
                    <GradientStop Color="#26000000" Offset="1"/>
                  </LinearGradientBrush>
                </Border.Background>
              </Border>
              <Border x:Name="sheen" CornerRadius="18" Opacity="0" IsHitTestVisible="False">
                <Border.Background>
                  <LinearGradientBrush StartPoint="{StaticResource KSheenFrom}" EndPoint="{StaticResource KSheenTo}">
                    <GradientStop Color="{StaticResource KSheenClear}" Offset="-0.3"/>
                    <GradientStop Color="{StaticResource KSheenLight}" Offset="-0.15"/>
                    <GradientStop Color="{StaticResource KSheenClear}" Offset="0"/>
                  </LinearGradientBrush>
                </Border.Background>
              </Border>
              <Border x:Name="hov" CornerRadius="18" Background="{TemplateBinding Foreground}" Opacity="0" IsHitTestVisible="False"/>
              <Border CornerRadius="18" BorderThickness="1" IsHitTestVisible="False">
                <Border.BorderBrush>
                  <LinearGradientBrush StartPoint="0,0" EndPoint="0,1">
                    <GradientStop Color="#A6FFFFFF" Offset="0"/>
                    <GradientStop Color="#33FFFFFF" Offset="0.45"/>
                    <GradientStop Color="#1AFFFFFF" Offset="1"/>
                  </LinearGradientBrush>
                </Border.BorderBrush>
              </Border>
              <ContentPresenter HorizontalAlignment="Center" VerticalAlignment="Center" Margin="{TemplateBinding Padding}"/>
            </Grid>
            <ControlTemplate.Triggers>
              <Trigger Property="IsMouseOver" Value="True">
                <Trigger.EnterActions>
                  <BeginStoryboard>
                    <Storyboard>
                      <DoubleAnimation Storyboard.TargetName="hov" Storyboard.TargetProperty="Opacity" To="0.10" Duration="0:0:0.12"/>
                      <DoubleAnimation Storyboard.TargetName="lift" Storyboard.TargetProperty="Opacity" To="0.6" Duration="0:0:0.2"/>
                      <DoubleAnimation Storyboard.TargetName="sheen" Storyboard.TargetProperty="Opacity" To="1" Duration="0:0:0.05"/>
                      <DoubleAnimation Storyboard.TargetName="sheen" Storyboard.TargetProperty="(Panel.Background).(GradientBrush.GradientStops)[0].(GradientStop.Offset)" From="-0.3" To="1" Duration="{StaticResource KSheenPass}"/>
                      <DoubleAnimation Storyboard.TargetName="sheen" Storyboard.TargetProperty="(Panel.Background).(GradientBrush.GradientStops)[1].(GradientStop.Offset)" From="-0.15" To="1.15" Duration="{StaticResource KSheenPass}"/>
                      <DoubleAnimation Storyboard.TargetName="sheen" Storyboard.TargetProperty="(Panel.Background).(GradientBrush.GradientStops)[2].(GradientStop.Offset)" From="0" To="1.3" Duration="{StaticResource KSheenPass}"/>
                    </Storyboard>
                  </BeginStoryboard>
                </Trigger.EnterActions>
                <Trigger.ExitActions>
                  <BeginStoryboard>
                    <Storyboard>
                      <DoubleAnimation Storyboard.TargetName="hov" Storyboard.TargetProperty="Opacity" To="0" Duration="0:0:0.18"/>
                      <DoubleAnimation Storyboard.TargetName="lift" Storyboard.TargetProperty="Opacity" To="0" Duration="0:0:0.18"/>
                      <DoubleAnimation Storyboard.TargetName="sheen" Storyboard.TargetProperty="Opacity" To="0" Duration="0:0:0.1"/>
                    </Storyboard>
                  </BeginStoryboard>
                </Trigger.ExitActions>
              </Trigger>
              <Trigger Property="IsPressed" Value="True">
                <Setter TargetName="root" Property="RenderTransform">
                  <Setter.Value>
                    <ScaleTransform ScaleX="0.97" ScaleY="0.97"/>
                  </Setter.Value>
                </Setter>
                <Setter TargetName="root" Property="Opacity" Value="0.88"/>
              </Trigger>
              <Trigger Property="IsEnabled" Value="False">
                <Setter TargetName="root" Property="Opacity" Value="0.4"/>
              </Trigger>
            </ControlTemplate.Triggers>
          </ControlTemplate>
        </Setter.Value>
      </Setter>
    </Style>

    <Style x:Key="KBtnGlass" TargetType="Button">
      <Setter Property="Height" Value="36"/>
      <Setter Property="Padding" Value="16,0"/>
      <Setter Property="Foreground" Value="#F5F7FC"/>
      <Setter Property="Background" Value="{StaticResource KGlassRaised}"/>
      <Setter Property="BorderBrush" Value="{StaticResource KEdge}"/>
      <Setter Property="BorderThickness" Value="1"/>
      <Setter Property="FontFamily" Value="{StaticResource DisplayFont}"/>
      <Setter Property="FontWeight" Value="Bold"/>
      <Setter Property="FontSize" Value="12"/>
      <Setter Property="Cursor" Value="Hand"/>
      <Setter Property="SnapsToDevicePixels" Value="True"/>
      <Setter Property="FocusVisualStyle" Value="{StaticResource KFocusRing}"/>
      <Setter Property="Template">
        <Setter.Value>
          <ControlTemplate TargetType="Button">
            <Grid x:Name="root" RenderTransformOrigin="0.5,0.5">
              <Border CornerRadius="18" Background="{TemplateBinding Background}" BorderBrush="{TemplateBinding BorderBrush}"
                      BorderThickness="{TemplateBinding BorderThickness}"/>
              <Border x:Name="hov" CornerRadius="18" Background="{TemplateBinding Foreground}" Opacity="0" IsHitTestVisible="False"/>
              <ContentPresenter HorizontalAlignment="Center" VerticalAlignment="Center" Margin="{TemplateBinding Padding}"/>
            </Grid>
            <ControlTemplate.Triggers>
              <Trigger Property="IsMouseOver" Value="True">
                <Trigger.EnterActions>
                  <BeginStoryboard>
                    <Storyboard>
                      <DoubleAnimation Storyboard.TargetName="hov" Storyboard.TargetProperty="Opacity" To="0.10" Duration="0:0:0.12"/>
                    </Storyboard>
                  </BeginStoryboard>
                </Trigger.EnterActions>
                <Trigger.ExitActions>
                  <BeginStoryboard>
                    <Storyboard>
                      <DoubleAnimation Storyboard.TargetName="hov" Storyboard.TargetProperty="Opacity" To="0" Duration="0:0:0.18"/>
                    </Storyboard>
                  </BeginStoryboard>
                </Trigger.ExitActions>
              </Trigger>
              <Trigger Property="IsPressed" Value="True">
                <Setter TargetName="root" Property="RenderTransform">
                  <Setter.Value>
                    <ScaleTransform ScaleX="0.97" ScaleY="0.97"/>
                  </Setter.Value>
                </Setter>
                <Setter TargetName="root" Property="Opacity" Value="0.85"/>
              </Trigger>
              <Trigger Property="IsEnabled" Value="False">
                <Setter TargetName="root" Property="Opacity" Value="0.4"/>
              </Trigger>
            </ControlTemplate.Triggers>
          </ControlTemplate>
        </Setter.Value>
      </Setter>
    </Style>

    <Style x:Key="KBtnGhost" TargetType="Button">
      <Setter Property="Height" Value="28"/>
      <Setter Property="Padding" Value="12,0"/>
      <Setter Property="Foreground" Value="#D5DCEB"/>
      <Setter Property="Background" Value="Transparent"/>
      <Setter Property="FontFamily" Value="{StaticResource DisplayFont}"/>
      <Setter Property="FontWeight" Value="Bold"/>
      <Setter Property="FontSize" Value="12"/>
      <Setter Property="Cursor" Value="Hand"/>
      <Setter Property="SnapsToDevicePixels" Value="True"/>
      <Setter Property="FocusVisualStyle" Value="{StaticResource KFocusRing}"/>
      <Setter Property="Template">
        <Setter.Value>
          <ControlTemplate TargetType="Button">
            <Grid x:Name="root" RenderTransformOrigin="0.5,0.5">
              <Border CornerRadius="14" Background="{TemplateBinding Background}"/>
              <Border x:Name="hov" CornerRadius="14" Background="{TemplateBinding Foreground}" Opacity="0" IsHitTestVisible="False"/>
              <ContentPresenter HorizontalAlignment="Center" VerticalAlignment="Center" Margin="{TemplateBinding Padding}"/>
            </Grid>
            <ControlTemplate.Triggers>
              <Trigger Property="IsMouseOver" Value="True">
                <Trigger.EnterActions>
                  <BeginStoryboard>
                    <Storyboard>
                      <DoubleAnimation Storyboard.TargetName="hov" Storyboard.TargetProperty="Opacity" To="0.12" Duration="0:0:0.12"/>
                    </Storyboard>
                  </BeginStoryboard>
                </Trigger.EnterActions>
                <Trigger.ExitActions>
                  <BeginStoryboard>
                    <Storyboard>
                      <DoubleAnimation Storyboard.TargetName="hov" Storyboard.TargetProperty="Opacity" To="0" Duration="0:0:0.18"/>
                    </Storyboard>
                  </BeginStoryboard>
                </Trigger.ExitActions>
              </Trigger>
              <Trigger Property="IsPressed" Value="True">
                <Setter TargetName="root" Property="RenderTransform">
                  <Setter.Value>
                    <ScaleTransform ScaleX="0.97" ScaleY="0.97"/>
                  </Setter.Value>
                </Setter>
                <Setter TargetName="root" Property="Opacity" Value="0.85"/>
              </Trigger>
              <Trigger Property="IsEnabled" Value="False">
                <Setter TargetName="root" Property="Opacity" Value="0.4"/>
              </Trigger>
            </ControlTemplate.Triggers>
          </ControlTemplate>
        </Setter.Value>
      </Setter>
    </Style>

    <Style x:Key="KBtnChip" TargetType="Button">
      <Setter Property="Height" Value="28"/>
      <Setter Property="Padding" Value="12,0"/>
      <Setter Property="Foreground" Value="#D5DCEB"/>
      <Setter Property="Background" Value="#70101729"/>
      <Setter Property="BorderBrush" Value="{StaticResource KHairline}"/>
      <Setter Property="BorderThickness" Value="1"/>
      <Setter Property="FontFamily" Value="{StaticResource MonoFont}"/>
      <Setter Property="FontSize" Value="11"/>
      <Setter Property="Cursor" Value="Hand"/>
      <Setter Property="SnapsToDevicePixels" Value="True"/>
      <Setter Property="FocusVisualStyle" Value="{StaticResource KFocusRing}"/>
      <Setter Property="Template">
        <Setter.Value>
          <ControlTemplate TargetType="Button">
            <Grid x:Name="root" RenderTransformOrigin="0.5,0.5">
              <Border CornerRadius="14" Background="{TemplateBinding Background}" BorderBrush="{TemplateBinding BorderBrush}"
                      BorderThickness="{TemplateBinding BorderThickness}"/>
              <Border x:Name="hov" CornerRadius="14" Background="{TemplateBinding Foreground}" Opacity="0" IsHitTestVisible="False"/>
              <ContentPresenter HorizontalAlignment="Center" VerticalAlignment="Center" Margin="{TemplateBinding Padding}"/>
            </Grid>
            <ControlTemplate.Triggers>
              <Trigger Property="IsMouseOver" Value="True">
                <Trigger.EnterActions>
                  <BeginStoryboard>
                    <Storyboard>
                      <DoubleAnimation Storyboard.TargetName="hov" Storyboard.TargetProperty="Opacity" To="0.12" Duration="0:0:0.12"/>
                    </Storyboard>
                  </BeginStoryboard>
                </Trigger.EnterActions>
                <Trigger.ExitActions>
                  <BeginStoryboard>
                    <Storyboard>
                      <DoubleAnimation Storyboard.TargetName="hov" Storyboard.TargetProperty="Opacity" To="0" Duration="0:0:0.18"/>
                    </Storyboard>
                  </BeginStoryboard>
                </Trigger.ExitActions>
              </Trigger>
              <Trigger Property="IsPressed" Value="True">
                <Setter TargetName="root" Property="RenderTransform">
                  <Setter.Value>
                    <ScaleTransform ScaleX="0.97" ScaleY="0.97"/>
                  </Setter.Value>
                </Setter>
                <Setter TargetName="root" Property="Opacity" Value="0.85"/>
              </Trigger>
              <Trigger Property="IsEnabled" Value="False">
                <Setter TargetName="root" Property="Opacity" Value="0.4"/>
              </Trigger>
            </ControlTemplate.Triggers>
          </ControlTemplate>
        </Setter.Value>
      </Setter>
    </Style>

    <Style x:Key="KBtnIcon" TargetType="Button">
      <Setter Property="Width" Value="30"/>
      <Setter Property="Height" Value="30"/>
      <Setter Property="Foreground" Value="#D5DCEB"/>
      <Setter Property="Background" Value="#70101729"/>
      <Setter Property="BorderBrush" Value="{StaticResource KHairline}"/>
      <Setter Property="BorderThickness" Value="1"/>
      <Setter Property="Cursor" Value="Hand"/>
      <Setter Property="SnapsToDevicePixels" Value="True"/>
      <Setter Property="FocusVisualStyle" Value="{StaticResource KFocusRing}"/>
      <Setter Property="Template">
        <Setter.Value>
          <ControlTemplate TargetType="Button">
            <Grid x:Name="root" RenderTransformOrigin="0.5,0.5">
              <Border CornerRadius="15" Background="{TemplateBinding Background}" BorderBrush="{TemplateBinding BorderBrush}"
                      BorderThickness="{TemplateBinding BorderThickness}"/>
              <Border x:Name="hov" CornerRadius="15" Background="{TemplateBinding Foreground}" Opacity="0" IsHitTestVisible="False"/>
              <ContentPresenter HorizontalAlignment="Center" VerticalAlignment="Center"/>
            </Grid>
            <ControlTemplate.Triggers>
              <Trigger Property="IsMouseOver" Value="True">
                <Trigger.EnterActions>
                  <BeginStoryboard>
                    <Storyboard>
                      <DoubleAnimation Storyboard.TargetName="hov" Storyboard.TargetProperty="Opacity" To="0.14" Duration="0:0:0.12"/>
                    </Storyboard>
                  </BeginStoryboard>
                </Trigger.EnterActions>
                <Trigger.ExitActions>
                  <BeginStoryboard>
                    <Storyboard>
                      <DoubleAnimation Storyboard.TargetName="hov" Storyboard.TargetProperty="Opacity" To="0" Duration="0:0:0.18"/>
                    </Storyboard>
                  </BeginStoryboard>
                </Trigger.ExitActions>
              </Trigger>
              <Trigger Property="IsPressed" Value="True">
                <Setter TargetName="root" Property="RenderTransform">
                  <Setter.Value>
                    <ScaleTransform ScaleX="0.94" ScaleY="0.94"/>
                  </Setter.Value>
                </Setter>
              </Trigger>
              <Trigger Property="IsEnabled" Value="False">
                <Setter TargetName="root" Property="Opacity" Value="0.4"/>
              </Trigger>
            </ControlTemplate.Triggers>
          </ControlTemplate>
        </Setter.Value>
      </Setter>
    </Style>

    <Style x:Key="KBtnIconClose" TargetType="Button" BasedOn="{StaticResource KBtnIcon}">
      <Setter Property="Template">
        <Setter.Value>
          <ControlTemplate TargetType="Button">
            <Grid x:Name="root" RenderTransformOrigin="0.5,0.5">
              <Border CornerRadius="15" Background="{TemplateBinding Background}" BorderBrush="{TemplateBinding BorderBrush}"
                      BorderThickness="{TemplateBinding BorderThickness}"/>
              <Border x:Name="hov" CornerRadius="15" Background="#E5484D" Opacity="0" IsHitTestVisible="False"/>
              <ContentPresenter HorizontalAlignment="Center" VerticalAlignment="Center"/>
            </Grid>
            <ControlTemplate.Triggers>
              <Trigger Property="IsMouseOver" Value="True">
                <Setter Property="Foreground" Value="#FFFFFF"/>
                <Trigger.EnterActions>
                  <BeginStoryboard>
                    <Storyboard>
                      <DoubleAnimation Storyboard.TargetName="hov" Storyboard.TargetProperty="Opacity" To="1" Duration="0:0:0.12"/>
                    </Storyboard>
                  </BeginStoryboard>
                </Trigger.EnterActions>
                <Trigger.ExitActions>
                  <BeginStoryboard>
                    <Storyboard>
                      <DoubleAnimation Storyboard.TargetName="hov" Storyboard.TargetProperty="Opacity" To="0" Duration="0:0:0.18"/>
                    </Storyboard>
                  </BeginStoryboard>
                </Trigger.ExitActions>
              </Trigger>
              <Trigger Property="IsPressed" Value="True">
                <Setter TargetName="root" Property="RenderTransform">
                  <Setter.Value>
                    <ScaleTransform ScaleX="0.94" ScaleY="0.94"/>
                  </Setter.Value>
                </Setter>
              </Trigger>
            </ControlTemplate.Triggers>
          </ControlTemplate>
        </Setter.Value>
      </Setter>
    </Style>

    <!-- Text field: a soft rectangle (buttons are capsules, fields are not), dark well, cyan caret and focus edge. -->
    <Style x:Key="KInput" TargetType="TextBox">
      <Setter Property="Height" Value="36"/>
      <Setter Property="Padding" Value="12,0"/>
      <Setter Property="Background" Value="{StaticResource KWell}"/>
      <Setter Property="Foreground" Value="#F5F7FC"/>
      <Setter Property="BorderBrush" Value="{StaticResource KHairline}"/>
      <Setter Property="BorderThickness" Value="1"/>
      <Setter Property="CaretBrush" Value="#5EE1FF"/>
      <Setter Property="SelectionBrush" Value="#885EE1FF"/>
      <Setter Property="FontSize" Value="12"/>
      <Setter Property="VerticalContentAlignment" Value="Center"/>
      <Setter Property="SnapsToDevicePixels" Value="True"/>
      <Setter Property="FocusVisualStyle" Value="{x:Null}"/>
      <Setter Property="Template">
        <Setter.Value>
          <ControlTemplate TargetType="TextBox">
            <Border x:Name="bd" CornerRadius="12" Background="{TemplateBinding Background}" BorderBrush="{TemplateBinding BorderBrush}"
                    BorderThickness="{TemplateBinding BorderThickness}" Padding="{TemplateBinding Padding}">
              <ScrollViewer x:Name="PART_ContentHost" VerticalAlignment="Center" Margin="0"
                            HorizontalScrollBarVisibility="Hidden" VerticalScrollBarVisibility="Hidden"/>
            </Border>
            <ControlTemplate.Triggers>
              <Trigger Property="IsMouseOver" Value="True">
                <Setter TargetName="bd" Property="BorderBrush" Value="#59FFFFFF"/>
              </Trigger>
              <Trigger Property="IsKeyboardFocused" Value="True">
                <Setter TargetName="bd" Property="BorderBrush" Value="#5EE1FF"/>
              </Trigger>
              <Trigger Property="IsEnabled" Value="False">
                <Setter TargetName="bd" Property="Opacity" Value="0.5"/>
              </Trigger>
            </ControlTemplate.Triggers>
          </ControlTemplate>
        </Setter.Value>
      </Setter>
    </Style>

    <!-- Check box: glass box, brand fill and a white tick when on. -->
    <Style x:Key="KCheck" TargetType="CheckBox">
      <Setter Property="Foreground" Value="#D5DCEB"/>
      <Setter Property="FontSize" Value="12"/>
      <Setter Property="Cursor" Value="Hand"/>
      <Setter Property="SnapsToDevicePixels" Value="True"/>
      <Setter Property="FocusVisualStyle" Value="{StaticResource KFocusRingField}"/>
      <Setter Property="Template">
        <Setter.Value>
          <ControlTemplate TargetType="CheckBox">
            <Grid Background="Transparent">
              <Grid.ColumnDefinitions>
                <ColumnDefinition Width="Auto"/>
                <ColumnDefinition Width="*"/>
              </Grid.ColumnDefinitions>
              <Grid Grid.Column="0" Width="18" Height="18" VerticalAlignment="Top" Margin="0,1,10,0">
                <Border x:Name="box" CornerRadius="5" Background="{StaticResource KWell}" BorderBrush="#59FFFFFF" BorderThickness="1"/>
                <Border x:Name="fill" CornerRadius="5" Background="{StaticResource KBrandFill}" Opacity="0"/>
                <Path x:Name="tick" Data="M4.2,9.4 L7.6,12.6 L13.8,5.8" Stroke="#FFFFFF" StrokeThickness="2"
                      StrokeStartLineCap="Round" StrokeEndLineCap="Round" StrokeLineJoin="Round" Opacity="0"/>
              </Grid>
              <ContentPresenter Grid.Column="1" VerticalAlignment="Center"/>
            </Grid>
            <ControlTemplate.Triggers>
              <Trigger Property="IsChecked" Value="True">
                <Setter TargetName="fill" Property="Opacity" Value="1"/>
                <Setter TargetName="tick" Property="Opacity" Value="1"/>
              </Trigger>
              <Trigger Property="IsMouseOver" Value="True">
                <Setter TargetName="box" Property="BorderBrush" Value="#5EE1FF"/>
              </Trigger>
              <Trigger Property="IsEnabled" Value="False">
                <Setter Property="Opacity" Value="0.45"/>
              </Trigger>
            </ControlTemplate.Triggers>
          </ControlTemplate>
        </Setter.Value>
      </Setter>
    </Style>

    <!-- Slim scroll bar for logs and long panels. -->
    <Style x:Key="KScrollThumb" TargetType="Thumb">
      <Setter Property="Template">
        <Setter.Value>
          <ControlTemplate TargetType="Thumb">
            <Border x:Name="thumbBd" Background="#4DFFFFFF" CornerRadius="3" Margin="2,1"/>
            <ControlTemplate.Triggers>
              <Trigger Property="IsMouseOver" Value="True">
                <Setter TargetName="thumbBd" Property="Background" Value="#99FFFFFF"/>
              </Trigger>
              <Trigger Property="IsDragging" Value="True">
                <Setter TargetName="thumbBd" Property="Background" Value="#5EE1FF"/>
              </Trigger>
            </ControlTemplate.Triggers>
          </ControlTemplate>
        </Setter.Value>
      </Setter>
    </Style>
    <Style x:Key="KScrollTrackBtn" TargetType="RepeatButton">
      <Setter Property="OverridesDefaultStyle" Value="True"/>
      <Setter Property="Focusable" Value="False"/>
      <Setter Property="IsTabStop" Value="False"/>
      <Setter Property="Template">
        <Setter.Value>
          <ControlTemplate TargetType="RepeatButton">
            <Rectangle Fill="Transparent"/>
          </ControlTemplate>
        </Setter.Value>
      </Setter>
    </Style>
    <Style TargetType="ScrollBar">
      <Setter Property="Width" Value="8"/>
      <Setter Property="MinWidth" Value="8"/>
      <Setter Property="Background" Value="Transparent"/>
      <Setter Property="Template">
        <Setter.Value>
          <ControlTemplate TargetType="ScrollBar">
            <Grid Background="Transparent" Margin="0,4">
              <Track x:Name="PART_Track" IsDirectionReversed="True">
                <Track.DecreaseRepeatButton>
                  <RepeatButton Style="{StaticResource KScrollTrackBtn}" Command="ScrollBar.PageUpCommand"/>
                </Track.DecreaseRepeatButton>
                <Track.Thumb>
                  <Thumb Style="{StaticResource KScrollThumb}" MinHeight="28"/>
                </Track.Thumb>
                <Track.IncreaseRepeatButton>
                  <RepeatButton Style="{StaticResource KScrollTrackBtn}" Command="ScrollBar.PageDownCommand"/>
                </Track.IncreaseRepeatButton>
              </Track>
            </Grid>
          </ControlTemplate>
        </Setter.Value>
      </Setter>
    </Style>

    <!-- Tooltip: the same glass, so a hint never pops up as a pale system box. -->
    <Style TargetType="ToolTip">
      <Setter Property="OverridesDefaultStyle" Value="True"/>
      <Setter Property="HasDropShadow" Value="False"/>
      <Setter Property="Foreground" Value="#F5F7FC"/>
      <Setter Property="FontFamily" Value="{StaticResource MonoFont}"/>
      <Setter Property="FontSize" Value="11"/>
      <Setter Property="Template">
        <Setter.Value>
          <ControlTemplate TargetType="ToolTip">
            <Border Background="#F20E1424" BorderBrush="#40FFFFFF" BorderThickness="1" CornerRadius="8" Padding="10,6">
              <ContentPresenter/>
            </Border>
          </ControlTemplate>
        </Setter.Value>
      </Setter>
    </Style>
    <!-- KIT:END -->
  </Window.Resources>

  <!-- Outer Full-Bleed 16:9 Dark Glass Shell -->
  <Border CornerRadius="20" Background="#0C111D" BorderBrush="#483EE6FF" BorderThickness="1.1" Margin="12">
    <Border.Effect>
      <DropShadowEffect Color="#000000" BlurRadius="28" ShadowDepth="6" Direction="270" Opacity="0.78"/>
    </Border.Effect>

    <Border CornerRadius="19" ClipToBounds="True">
      <Grid>
        <!-- LAYER 0: FULL-BLEED BESPOKE KAFKA INSTALLER HERO + LEFT FROSTED BLUR LENS -->
        <!-- Kafka in 3D: backdrop, threads behind her, Kafka, threads in front (built by the HERO block below) -->
        <Grid x:Name="HeroStage" IsHitTestVisible="False" ClipToBounds="True"/>

        <Border HorizontalAlignment="Left" Width="676" Margin="12,12,0,12" CornerRadius="18" ClipToBounds="True" Opacity="0.78" IsHitTestVisible="False">
          <!-- A live, blurred copy of the stage under the glass (the HERO block fills it); it reaches 30 px past
               the glass on every side so the blur has no dark rim -->
          <Rectangle x:Name="HeroLens" Margin="-30">
            <Rectangle.Effect><BlurEffect Radius="26" RenderingBias="Performance"/></Rectangle.Effect>
          </Rectangle>
        </Border>

        <Rectangle IsHitTestVisible="False">
          <Rectangle.Fill>
            <LinearGradientBrush StartPoint="0,0.5" EndPoint="1,0.5">
              <GradientStop Color="#C40A1022" Offset="0.00"/>
              <GradientStop Color="#AC0E162E" Offset="0.46"/>
              <GradientStop Color="#58121B36" Offset="0.56"/>
              <GradientStop Color="#000C111D" Offset="0.65"/>
              <GradientStop Color="#000C111D" Offset="1.00"/>
            </LinearGradientBrush>
          </Rectangle.Fill>
        </Rectangle>

        <!-- LAYER 2: TOP BAR (plain KTextLabel caption left, window buttons right, matching Voice Studio) -->
        <Border x:Name="DragBar" VerticalAlignment="Top" Height="44" Background="Transparent" Padding="24,10,16,0">
          <Grid>
            <TextBlock Text="INSTALLER" Style="{StaticResource KTextLabel}" VerticalAlignment="Center"/>
            <StackPanel Orientation="Horizontal" HorizontalAlignment="Right" VerticalAlignment="Center">
              <Button x:Name="MinBtn" Style="{StaticResource KBtnIcon}" ToolTip="Minimize" Margin="0,0,6,0">
                <Path Width="10" Height="2" Stretch="Uniform" Fill="{Binding Foreground, RelativeSource={RelativeSource AncestorType=Button}}" Data="M0,0 H10 V1.5 H0 Z"/>
              </Button>
              <Button x:Name="CloseBtn" Style="{StaticResource KBtnIconClose}" ToolTip="Close">
                <Path Width="10" Height="10" Stretch="Uniform" Stroke="{Binding Foreground, RelativeSource={RelativeSource AncestorType=Button}}" StrokeThickness="1.7" Data="M1,1 L9,9 M9,1 L1,9"/>
              </Button>
            </StackPanel>
          </Grid>
        </Border>

        <!-- LAYER 3: LEFT FROSTED GLASS COLUMN (648px wide, matching Voice Studio) -->
        <Grid HorizontalAlignment="Left" Width="648" Margin="24,44,0,16">
          <Grid.RowDefinitions>
            <RowDefinition Height="Auto"/>
            <RowDefinition Height="*"/>
            <RowDefinition Height="Auto"/>
          </Grid.RowDefinitions>

          <!-- HEADER: AVATAR RINGS + TITLE + HARDWARE SUMMARY -->
          <Grid Grid.Row="0" Margin="0,4,0,14">
            <Grid.ColumnDefinitions>
              <ColumnDefinition Width="Auto"/>
              <ColumnDefinition Width="*"/>
            </Grid.ColumnDefinitions>
            <Grid Grid.Column="0" Width="96" Height="96" Margin="0,0,16,0" VerticalAlignment="Center">
              <Ellipse Width="94" Height="94" StrokeThickness="2.6" StrokeDashArray="18 5 4 5" RenderTransformOrigin="0.5,0.5">
                <Ellipse.Stroke>
                  <LinearGradientBrush StartPoint="0,0" EndPoint="1,1">
                    <GradientStop Color="#3EE6FF" Offset="0"/>
                    <GradientStop Color="#6378FF" Offset="0.45"/>
                    <GradientStop Color="#A855F7" Offset="0.8"/>
                    <GradientStop Color="#E03B9D" Offset="1"/>
                  </LinearGradientBrush>
                </Ellipse.Stroke>
                <Ellipse.Effect><DropShadowEffect Color="#3EE6FF" BlurRadius="18" ShadowDepth="0" Opacity="0.85"/></Ellipse.Effect>
                <Ellipse.RenderTransform><RotateTransform x:Name="AvOuterRot" Angle="0"/></Ellipse.RenderTransform>
              </Ellipse>
              <Ellipse Width="82" Height="82" StrokeThickness="1.8" StrokeDashArray="10 6" RenderTransformOrigin="0.5,0.5">
                <Ellipse.Stroke>
                  <LinearGradientBrush StartPoint="1,0" EndPoint="0,1">
                    <GradientStop Color="#C084FC" Offset="0"/>
                    <GradientStop Color="#3EE6FF" Offset="0.55"/>
                    <GradientStop Color="#9A3CF5" Offset="1"/>
                  </LinearGradientBrush>
                </Ellipse.Stroke>
                <Ellipse.RenderTransform><RotateTransform x:Name="AvInnerRot" Angle="90"/></Ellipse.RenderTransform>
              </Ellipse>
              <Grid Width="72" Height="72">
                <Grid.Clip><EllipseGeometry Center="36,36" RadiusX="36" RadiusY="36"/></Grid.Clip>
                <Image x:Name="AvatarImg" Width="88" Height="88" Margin="-8" Stretch="UniformToFill"/>
              </Grid>
            </Grid>

            <StackPanel Grid.Column="1" VerticalAlignment="Center">
              <TextBlock x:Name="HeroTitle" Text="TRUE KAFKA TTS" Style="{StaticResource KTextTitle}">
                <TextBlock.Effect><DropShadowEffect Color="#060912" BlurRadius="18" ShadowDepth="2" Direction="270" Opacity="0.95"/></TextBlock.Effect>
              </TextBlock>
              <StackPanel Orientation="Horizontal" Margin="0,4,0,5">
                <TextBlock x:Name="ModeBadge" Text="FRESH INSTALL" Foreground="{StaticResource KAccent}" FontFamily="{StaticResource DisplayFont}" FontSize="12" FontWeight="ExtraBold"/>
                <TextBlock Text="  &#x00B7;  " Foreground="{StaticResource KInkFaint}" FontSize="12"/>
                <TextBlock x:Name="GpuLabel" Text="Scanning GPU..." Foreground="{StaticResource KInk}" FontSize="11" VerticalAlignment="Center"/>
              </StackPanel>
              <TextBlock x:Name="DiskLabel" Text="Checking disk..." Style="{StaticResource KTextMeta}"/>
            </StackPanel>
          </Grid>

          <!-- ==================== PANEL A: PERSONALIZE & INSTALL ==================== -->
          <Grid x:Name="SetupPanel" Grid.Row="1" Visibility="Visible">
            <Grid.RowDefinitions>
              <RowDefinition Height="Auto"/>
              <RowDefinition Height="*"/>
              <RowDefinition Height="Auto"/>
            </Grid.RowDefinitions>

            <!-- WoW & Spoken Players Addon Check (shared KCard surface) -->
            <Border Grid.Row="0" Style="{StaticResource KCard}" Padding="18,12" Margin="0,0,0,12">
              <StackPanel>
                <Grid Margin="0,0,0,4">
                  <TextBlock Text="WORLD OF WARCRAFT" Style="{StaticResource KTextLabel}" Foreground="{StaticResource KAccent}" VerticalAlignment="Center"/>
                  <TextBlock x:Name="SourceLabel" Text="All-in-one kit" Style="{StaticResource KTextLabel}" Foreground="{StaticResource KInkMuted}" HorizontalAlignment="Right" VerticalAlignment="Center"/>
                </Grid>
                <TextBlock x:Name="WowHintLabel" Text="Checking World of Warcraft..." Style="{StaticResource KTextBody}" FontSize="11"/>
              </StackPanel>
            </Border>

            <!-- Configuration Card (shared KCard surface + KCheck + KWellCard) -->
            <Border Grid.Row="1" Style="{StaticResource KCard}" Padding="18,15" Margin="0,0,0,14">
              <StackPanel>
                <TextBlock Text="YOUR NAME (HOW KAFKA GREETS YOU)" Style="{StaticResource KTextLabel}" Margin="2,0,0,5"/>
                <Grid Margin="0,0,0,4">
                  <TextBox x:Name="PlayerNameBox" Style="{StaticResource KInput}" Text=""/>
                  <TextBlock x:Name="PlayerNameHint" Text="Your name" Style="{StaticResource KTextMeta}" FontSize="12" Margin="14,0,0,0"
                             VerticalAlignment="Center" IsHitTestVisible="False"/>
                </Grid>
                <TextBlock Text="Used in voice tests and greetings; leave it empty and Kafka says Hi there. You can change it any time in the app." Style="{StaticResource KTextMeta}" FontSize="10" Margin="2,0,0,12"/>

                <TextBlock Text="INSTALL FOLDER" Style="{StaticResource KTextLabel}" Margin="2,0,0,5"/>
                <Grid Margin="0,0,0,14">
                  <Grid.ColumnDefinitions>
                    <ColumnDefinition Width="*"/>
                    <ColumnDefinition Width="Auto"/>
                  </Grid.ColumnDefinitions>
                  <TextBox x:Name="InstallDirBox" Grid.Column="0" Style="{StaticResource KInput}" Margin="0,0,8,0"/>
                  <Button x:Name="BrowseDirBtn" Grid.Column="1" Content="BROWSE..." Style="{StaticResource KBtnGlass}"/>
                </Grid>

                <CheckBox x:Name="ChkTasks" Style="{StaticResource KCheck}" IsChecked="True" Margin="2,0,0,12">
                  <TextBlock Text="Start True Kafka TTS in the tray when Windows starts; it starts the TTS server (recommended)" TextWrapping="Wrap"/>
                </CheckBox>

                <Border Style="{StaticResource KWellCard}" Padding="13,10">
                  <TextBlock Style="{StaticResource KTextMeta}" TextWrapping="Wrap" LineHeight="16"
                             Text="Includes Qwen3-TTS 1.7B GPU voice, instant Kafka Piper CPU fallback, per-PC signed 64-bit Rust SAPI 5 bridge ('Spoken Players Kafka') and the True Kafka TTS app."/>
                </Border>
              </StackPanel>
            </Border>

            <!-- Action Row -->
            <Grid Grid.Row="2">
              <StackPanel Orientation="Horizontal" HorizontalAlignment="Left">
                <Button x:Name="InstallBtn" Style="{StaticResource KBtnPrimary}" Margin="0,0,9,0">
                  <StackPanel Orientation="Horizontal" VerticalAlignment="Center">
                    <Path Width="9" Height="10" Stretch="Uniform" Fill="#FFFFFF" Data="M1,0 L10,5.5 L1,11 Z" Margin="1,0,8,0"/>
                    <TextBlock Text="INSTALL TRUE KAFKA TTS" VerticalAlignment="Center"/>
                  </StackPanel>
                </Button>
                <Button x:Name="GuidePreviewBtn" Content="SETUP GUIDE" Style="{StaticResource KBtnGlass}" Margin="0,0,8,0"/>
                <Button x:Name="HelperPreviewBtn" Content="THE APP" Style="{StaticResource KBtnGlass}"/>
              </StackPanel>
              <Button x:Name="CancelBtn" Content="Cancel" Style="{StaticResource KBtnGhost}" Foreground="{StaticResource KInkMuted}" HorizontalAlignment="Right" VerticalAlignment="Center"/>
            </Grid>
          </Grid>

          <!-- ==================== PANEL B: LIVE 7-STEP INSTALL CONSOLE ==================== -->
          <Grid x:Name="ProgressPanel" Grid.Row="1" Visibility="Collapsed">
            <Grid.RowDefinitions>
              <RowDefinition Height="Auto"/>
              <RowDefinition Height="Auto"/>
              <RowDefinition Height="*"/>
              <RowDefinition Height="Auto"/>
            </Grid.RowDefinitions>

            <!-- Progress Header Card (KCard + silk thread + diamond needle node) -->
            <Border Grid.Row="0" Style="{StaticResource KCard}" Padding="18,13" Margin="0,0,0,10">
              <StackPanel>
                <Grid>
                  <TextBlock x:Name="StepTitle" Text="STEP 01 OF 07  &#x00B7;  PRE-FLIGHT CHECK" Style="{StaticResource KTextHeading}"
                             VerticalAlignment="Center" Margin="0,0,130,0" TextTrimming="CharacterEllipsis"/>
                  <StackPanel Orientation="Horizontal" HorizontalAlignment="Right" VerticalAlignment="Center">
                    <TextBlock x:Name="StatusTag" Text="INSTALLING" Style="{StaticResource KTextLabel}" Foreground="{StaticResource KBrand}" VerticalAlignment="Center" Margin="0,0,10,0"/>
                    <TextBlock x:Name="StepPct" Text="0%" Foreground="{StaticResource KAccent}" FontFamily="{StaticResource DisplayFont}" FontSize="15" FontWeight="ExtraBold" VerticalAlignment="Center"/>
                  </StackPanel>
                </Grid>

                <!-- Silk thread progress track with glowing diamond needle node -->
                <Grid x:Name="ProgTrack" Height="16" Margin="0,8,0,6">
                  <Border Height="2" Background="#2EFFFFFF" CornerRadius="1" VerticalAlignment="Center"/>
                  <Border x:Name="ProgressFill" Height="3" HorizontalAlignment="Left" Width="12" CornerRadius="1.5" VerticalAlignment="Center">
                    <Border.Background>
                      <LinearGradientBrush StartPoint="0,0" EndPoint="1,0">
                        <GradientStop Color="#DB2F8C" Offset="0"/>
                        <GradientStop Color="#8B3FE8" Offset="0.55"/>
                        <GradientStop Color="#5EE1FF" Offset="1"/>
                      </LinearGradientBrush>
                    </Border.Background>
                  </Border>
                  <Border x:Name="ProgressNode" Width="9" Height="9" CornerRadius="1.5" Background="#FFFFFF"
                          HorizontalAlignment="Left" VerticalAlignment="Center" RenderTransformOrigin="0.5,0.5">
                    <Border.Effect>
                      <DropShadowEffect x:Name="ProgressNodeGlow" Color="#5EE1FF" BlurRadius="12" ShadowDepth="0" Opacity="0.95"/>
                    </Border.Effect>
                    <Border.RenderTransform>
                      <TransformGroup>
                        <RotateTransform Angle="45"/>
                        <TranslateTransform x:Name="ProgressNodeTx" X="8" Y="0"/>
                      </TransformGroup>
                    </Border.RenderTransform>
                  </Border>
                </Grid>

                <TextBlock x:Name="StepSub" Text="Hands-free setup running - keep this window open." Style="{StaticResource KTextMeta}" TextWrapping="Wrap"/>
              </StackPanel>
            </Border>

            <!-- 7-Step Rail (top rule per step: muted = to do, magenta = current, green + tick = done) -->
            <UniformGrid Grid.Row="1" Columns="7" Margin="2,2,2,10">
              <StackPanel Margin="0,0,6,0">
                <Border x:Name="StepRule1" Height="2" CornerRadius="1" Background="#2EFFFFFF" Margin="0,0,0,5"/>
                <StackPanel Orientation="Horizontal">
                  <Path x:Name="StepTick1" Width="8" Height="8" Data="M1,4.5 L3.5,7 L7.5,1.5" Stroke="#4FD8A0" StrokeThickness="1.6" StrokeStartLineCap="Round" StrokeEndLineCap="Round" Visibility="Collapsed" Margin="0,0,4,0" VerticalAlignment="Center"/>
                  <TextBlock x:Name="StepNum1" Text="01" FontFamily="{StaticResource DisplayFont}" FontWeight="Bold" FontSize="10" Foreground="#64718F" Margin="0,0,4,0"/>
                  <TextBlock x:Name="StepName1" Text="CHECK" FontFamily="{StaticResource DisplayFont}" FontWeight="Bold" FontSize="10" Foreground="#64718F"/>
                </StackPanel>
              </StackPanel>
              <StackPanel Margin="0,0,6,0">
                <Border x:Name="StepRule2" Height="2" CornerRadius="1" Background="#2EFFFFFF" Margin="0,0,0,5"/>
                <StackPanel Orientation="Horizontal">
                  <Path x:Name="StepTick2" Width="8" Height="8" Data="M1,4.5 L3.5,7 L7.5,1.5" Stroke="#4FD8A0" StrokeThickness="1.6" StrokeStartLineCap="Round" StrokeEndLineCap="Round" Visibility="Collapsed" Margin="0,0,4,0" VerticalAlignment="Center"/>
                  <TextBlock x:Name="StepNum2" Text="02" FontFamily="{StaticResource DisplayFont}" FontWeight="Bold" FontSize="10" Foreground="#64718F" Margin="0,0,4,0"/>
                  <TextBlock x:Name="StepName2" Text="SIGN" FontFamily="{StaticResource DisplayFont}" FontWeight="Bold" FontSize="10" Foreground="#64718F"/>
                </StackPanel>
              </StackPanel>
              <StackPanel Margin="0,0,6,0">
                <Border x:Name="StepRule3" Height="2" CornerRadius="1" Background="#2EFFFFFF" Margin="0,0,0,5"/>
                <StackPanel Orientation="Horizontal">
                  <Path x:Name="StepTick3" Width="8" Height="8" Data="M1,4.5 L3.5,7 L7.5,1.5" Stroke="#4FD8A0" StrokeThickness="1.6" StrokeStartLineCap="Round" StrokeEndLineCap="Round" Visibility="Collapsed" Margin="0,0,4,0" VerticalAlignment="Center"/>
                  <TextBlock x:Name="StepNum3" Text="03" FontFamily="{StaticResource DisplayFont}" FontWeight="Bold" FontSize="10" Foreground="#64718F" Margin="0,0,4,0"/>
                  <TextBlock x:Name="StepName3" Text="PYTHON" FontFamily="{StaticResource DisplayFont}" FontWeight="Bold" FontSize="10" Foreground="#64718F"/>
                </StackPanel>
              </StackPanel>
              <StackPanel Margin="0,0,6,0">
                <Border x:Name="StepRule4" Height="2" CornerRadius="1" Background="#2EFFFFFF" Margin="0,0,0,5"/>
                <StackPanel Orientation="Horizontal">
                  <Path x:Name="StepTick4" Width="8" Height="8" Data="M1,4.5 L3.5,7 L7.5,1.5" Stroke="#4FD8A0" StrokeThickness="1.6" StrokeStartLineCap="Round" StrokeEndLineCap="Round" Visibility="Collapsed" Margin="0,0,4,0" VerticalAlignment="Center"/>
                  <TextBlock x:Name="StepNum4" Text="04" FontFamily="{StaticResource DisplayFont}" FontWeight="Bold" FontSize="10" Foreground="#64718F" Margin="0,0,4,0"/>
                  <TextBlock x:Name="StepName4" Text="SERVER" FontFamily="{StaticResource DisplayFont}" FontWeight="Bold" FontSize="10" Foreground="#64718F"/>
                </StackPanel>
              </StackPanel>
              <StackPanel Margin="0,0,6,0">
                <Border x:Name="StepRule5" Height="2" CornerRadius="1" Background="#2EFFFFFF" Margin="0,0,0,5"/>
                <StackPanel Orientation="Horizontal">
                  <Path x:Name="StepTick5" Width="8" Height="8" Data="M1,4.5 L3.5,7 L7.5,1.5" Stroke="#4FD8A0" StrokeThickness="1.6" StrokeStartLineCap="Round" StrokeEndLineCap="Round" Visibility="Collapsed" Margin="0,0,4,0" VerticalAlignment="Center"/>
                  <TextBlock x:Name="StepNum5" Text="05" FontFamily="{StaticResource DisplayFont}" FontWeight="Bold" FontSize="10" Foreground="#64718F" Margin="0,0,4,0"/>
                  <TextBlock x:Name="StepName5" Text="SAPI-5" FontFamily="{StaticResource DisplayFont}" FontWeight="Bold" FontSize="10" Foreground="#64718F"/>
                </StackPanel>
              </StackPanel>
              <StackPanel Margin="0,0,6,0">
                <Border x:Name="StepRule6" Height="2" CornerRadius="1" Background="#2EFFFFFF" Margin="0,0,0,5"/>
                <StackPanel Orientation="Horizontal">
                  <Path x:Name="StepTick6" Width="8" Height="8" Data="M1,4.5 L3.5,7 L7.5,1.5" Stroke="#4FD8A0" StrokeThickness="1.6" StrokeStartLineCap="Round" StrokeEndLineCap="Round" Visibility="Collapsed" Margin="0,0,4,0" VerticalAlignment="Center"/>
                  <TextBlock x:Name="StepNum6" Text="06" FontFamily="{StaticResource DisplayFont}" FontWeight="Bold" FontSize="10" Foreground="#64718F" Margin="0,0,4,0"/>
                  <TextBlock x:Name="StepName6" Text="TRAY" FontFamily="{StaticResource DisplayFont}" FontWeight="Bold" FontSize="10" Foreground="#64718F"/>
                </StackPanel>
              </StackPanel>
              <StackPanel>
                <Border x:Name="StepRule7" Height="2" CornerRadius="1" Background="#2EFFFFFF" Margin="0,0,0,5"/>
                <StackPanel Orientation="Horizontal">
                  <Path x:Name="StepTick7" Width="8" Height="8" Data="M1,4.5 L3.5,7 L7.5,1.5" Stroke="#4FD8A0" StrokeThickness="1.6" StrokeStartLineCap="Round" StrokeEndLineCap="Round" Visibility="Collapsed" Margin="0,0,4,0" VerticalAlignment="Center"/>
                  <TextBlock x:Name="StepNum7" Text="07" FontFamily="{StaticResource DisplayFont}" FontWeight="Bold" FontSize="10" Foreground="#64718F" Margin="0,0,4,0"/>
                  <TextBlock x:Name="StepName7" Text="TEST" FontFamily="{StaticResource DisplayFont}" FontWeight="Bold" FontSize="10" Foreground="#64718F"/>
                </StackPanel>
              </StackPanel>
            </UniformGrid>

            <!-- Live Multi-Source Install Console Card -->
            <Border Grid.Row="2" Style="{StaticResource KCard}" Padding="14,10">
              <Grid>
                <Grid.RowDefinitions>
                  <RowDefinition Height="Auto"/>
                  <RowDefinition Height="*"/>
                </Grid.RowDefinitions>
                <Grid Grid.Row="0" Margin="2,0,0,8">
                  <StackPanel Orientation="Horizontal" VerticalAlignment="Center">
                    <TextBlock Text="INSTALL CONSOLE" Style="{StaticResource KTextLabel}" VerticalAlignment="Center" Margin="0,0,10,0"/>
                    <TextBlock x:Name="LogMetaLabel" Text="install, server, qwen, bridge and app logs" Style="{StaticResource KTextMeta}" FontSize="10" VerticalAlignment="Center"/>
                  </StackPanel>
                  <StackPanel Orientation="Horizontal" HorizontalAlignment="Right" VerticalAlignment="Center">
                    <Button x:Name="CopyLogBtn" Content="Copy" Style="{StaticResource KBtnGhost}" Margin="0,0,2,0" ToolTip="Copy install console log to clipboard"/>
                    <Button x:Name="OpenLogBtn" Content="Open log" Style="{StaticResource KBtnGhost}" ToolTip="Open install-live.log"/>
                  </StackPanel>
                </Grid>
                <Border Grid.Row="1" Style="{StaticResource KWellCard}" Padding="10,8">
                  <TextBox x:Name="LogBox" Background="Transparent" Foreground="{StaticResource KInk}" BorderThickness="0"
                           IsReadOnly="True" IsReadOnlyCaretVisible="False" TextWrapping="Wrap"
                           VerticalScrollBarVisibility="Auto" HorizontalScrollBarVisibility="Disabled"
                           FontFamily="{StaticResource MonoFont}" FontSize="11"/>
                </Border>
              </Grid>
            </Border>

            <!-- Bottom Dock: Running / Done / Failed -->
            <Grid Grid.Row="3" Margin="0,12,0,0">
              <Grid x:Name="RunningDock" Visibility="Visible">
                <TextBlock Text="Streaming live output. Do not close this window until setup finishes." Style="{StaticResource KTextMeta}" VerticalAlignment="Center"/>
                <Button x:Name="AbortInstallBtn" Content="Cancel" Style="{StaticResource KBtnGhost}" Foreground="{StaticResource KInkMuted}" HorizontalAlignment="Right"/>
              </Grid>

              <Grid x:Name="DoneDock" Visibility="Collapsed">
                <StackPanel Orientation="Horizontal" HorizontalAlignment="Left">
                  <Button x:Name="DoneHelperBtn" Content="OPEN TRUE KAFKA TTS" Style="{StaticResource KBtnPrimary}" Margin="0,0,8,0"/>
                  <Button x:Name="DoneGuideBtn" Content="SETUP GUIDE" Style="{StaticResource KBtnGlass}" Margin="0,0,8,0"/>
                  <Button x:Name="DoneTestBtn" Content="TEST VOICE" Style="{StaticResource KBtnGlass}" Margin="0,0,8,0"/>
                  <Button x:Name="DoneSimBtn" Content="SIMULATE WOW" Style="{StaticResource KBtnGlass}"/>
                </StackPanel>
                <Button x:Name="DoneCloseBtn" Content="FINISH" Style="{StaticResource KBtnGlass}" HorizontalAlignment="Right"/>
              </Grid>

              <Grid x:Name="FailedDock" Visibility="Collapsed">
                <StackPanel Orientation="Horizontal" HorizontalAlignment="Left">
                  <Button x:Name="RetryInstallBtn" Content="TRY AGAIN" Style="{StaticResource KBtnPrimary}" Margin="0,0,8,0"/>
                  <Button x:Name="FailCopyLogBtn" Content="COPY LOG" Style="{StaticResource KBtnGlass}" Margin="0,0,8,0"/>
                  <Button x:Name="FailOpenLogsBtn" Content="OPEN LOGS FOLDER" Style="{StaticResource KBtnGlass}"/>
                </StackPanel>
                <Button x:Name="FailCloseBtn" Content="Close" Style="{StaticResource KBtnGhost}" Foreground="{StaticResource KInkMuted}" HorizontalAlignment="Right" VerticalAlignment="Center"/>
              </Grid>
            </Grid>
          </Grid>

          <!-- FOOTER TELEMETRY -->
          <Grid Grid.Row="2" Margin="4,10,4,0">
            <TextBlock Text="QWEN3-TTS 1.7B GPU  &#x00B7;  PIPER CPU BACKUP  &#x00B7;  SIGNED RUST SAPI-5" Foreground="{StaticResource KInkFaint}" FontSize="10"/>
            <TextBlock x:Name="FooterGh" Text="github.com/T-J-X/True-Kafka-TTS" Foreground="{StaticResource KAccent}" FontSize="10" HorizontalAlignment="Right" Cursor="Hand"/>
          </Grid>
        </Grid>

        <!-- SIGNATURE BOTTOM-RIGHT FLOATING BY TJX LOCKUP (NO SLAB) -->
        <Border x:Name="TjxBadge" HorizontalAlignment="Right" VerticalAlignment="Bottom" Margin="0,0,22,16"
                Background="Transparent" BorderBrush="Transparent" BorderThickness="0" Padding="4,2"
                Cursor="Hand" ToolTip="Open https://github.com/T-J-X/True-Kafka-TTS">
          <StackPanel Orientation="Horizontal" VerticalAlignment="Center">
            <TextBlock Text="BY" Foreground="#FFFFFF" FontFamily="{StaticResource DisplayFont}" FontSize="20" FontWeight="Black" FontStyle="Italic"
                       VerticalAlignment="Center" Margin="0,0,10,0" RenderTransformOrigin="0.5,0.5">
              <TextBlock.RenderTransform><SkewTransform AngleX="-10"/></TextBlock.RenderTransform>
              <TextBlock.Effect><DropShadowEffect Color="#000000" BlurRadius="14" ShadowDepth="2" Direction="270" Opacity="0.92"/></TextBlock.Effect>
            </TextBlock>
            <Grid Width="134" Height="54" ClipToBounds="False">
              <Image x:Name="LogoCyan" Width="134" Height="54" Stretch="Uniform" Opacity="0">
                <Image.RenderTransform>
                  <TransformGroup><SkewTransform x:Name="LogoCyanSkew" AngleX="0"/><TranslateTransform x:Name="LogoCyanTx" X="0" Y="0"/></TransformGroup>
                </Image.RenderTransform>
              </Image>
              <Image x:Name="LogoMag" Width="134" Height="54" Stretch="Uniform" Opacity="0">
                <Image.RenderTransform>
                  <TransformGroup><SkewTransform x:Name="LogoMagSkew" AngleX="0"/><TranslateTransform x:Name="LogoMagTx" X="0" Y="0"/></TransformGroup>
                </Image.RenderTransform>
              </Image>
              <Image x:Name="LogoBase" Width="134" Height="54" Stretch="Uniform">
                <Image.Effect><DropShadowEffect Color="#7C6BFF" BlurRadius="16" ShadowDepth="0" Opacity="0.72"/></Image.Effect>
                <Image.RenderTransform>
                  <TransformGroup><SkewTransform x:Name="LogoBaseSkew" AngleX="0"/><TranslateTransform x:Name="LogoBaseTx" X="0" Y="0"/></TransformGroup>
                </Image.RenderTransform>
              </Image>
              <Image x:Name="LogoTear" Width="134" Height="54" Stretch="Uniform" Opacity="0">
                <Image.RenderTransform><TranslateTransform x:Name="LogoTearTx" X="0" Y="0"/></Image.RenderTransform>
              </Image>
            </Grid>
          </StackPanel>
        </Border>
        <!-- The kit's sheen over the whole screen (KSheenLayer): the hero, the glass cards and the buttons catch the same
             light. The HERO block shows it only while the window can be seen and Windows' animations are on. -->
        <ContentControl x:Name="SheenLayer" Style="{StaticResource KSheenLayer}" Visibility="Collapsed"/>
      </Grid>
    </Border>
  </Border>
</Window>
'@
$xamlResolved = $xamlRaw.Replace('__DISPLAY_FONT__', $DisplayFontSpec).Replace('__MONO_FONT__', $MonoFontSpec)
$window = [Windows.Markup.XamlReader]::Parse($xamlResolved)

function Find-El([string]$name) { return $window.FindName($name) }

function Load-Bitmap([string]$path) {
    if (-not (Test-Path -LiteralPath $path)) { return $null }
    $bi = New-Object Windows.Media.Imaging.BitmapImage
    $bi.BeginInit()
    $bi.UriSource = New-Object Uri($path)
    $bi.CacheOption = [Windows.Media.Imaging.BitmapCacheOption]::OnLoad
    $bi.EndInit()
    $bi.Freeze()
    return $bi
}

# HERO:BEGIN  Kafka in 3D. This block is byte-identical in helper-ui.ps1, installer-ui.ps1 and download-ui.ps1
# (install/tests/test_ui_design.py checks it, and that every file it names is in assets\ at the same size).
# A hero is one picture in three files: the art, the art with Kafka painted out (_clean.jpg) and Kafka's
# outline as an alpha mask (_mask.png). The stage stacks them as: backdrop, threads behind her, Kafka, threads
# in front, so her glowing silk threads wrap round her body. The mouse moves the layers by depth, the camera
# drifts slowly in, and a change of hero cross-fades with a short tape glitch. The frosted glass on the left
# blurs a live copy of the stage, so it always matches what is under it. Without the mask and the clean plate
# the art is shown flat, with no threads. Depth: a soft shadow of her falls on the backdrop, a rim of light in the
# threads' colour glows round her from above (brighter while she speaks), and as the camera drifts in the nearer
# layers grow a little more than the far ones, so the scene opens up in depth. Motion stops when Windows' animations are off, when the window is
# minimised or hidden, and for the screenshot runs (which get a still frame). At rest the threads are calm: dim,
# slow and close round her. While she speaks they follow her voice (Set-HeroVoice): brighter, quicker, opening out.
# Rings (art pixels): centre x, centre y, radius x, radius y, tilt in degrees, seconds per turn, direction
# (1 or -1), share of the ring the light covers, line width. Each scene has its own threads, fitted to her pose:
# rings round her body sized to her width at that height and tilted with her lean, and small quick ones round an arm
# or a prop where the pose has one (the microphone, a raised hand, the arm she leans on), each with its own speed.
# Focus: the point the camera drifts towards.
# Spot (optional, art pixels): 'x y r; x1,y1 x2,y2 ...' a heartbeat on her at (x, y), radius r: light runs along the
# path (e.g. a stethoscope's tubing) to the point, which glows twice a beat (lub-dub) and sends out a ripple.
# A screen can have alternates, '<id>_alt1', '<id>_alt2', ...: each window picks one of them (or the main one) the
# first time it shows that screen and keeps it, so the scene changes from one launch to the next (Get-HeroPick).
$script:HeroSpec = @{
    'download'      = @{ Art = 'kafka_hero_lace_desk.jpg';    Focus = '0.79,0.22'; Rings = '1445 625 275 48 -6 13 1 0.32 4.4; 1465 455 260 45 8 17 -1 0.26 3.6; 1622 650 42 13 -6 10 1 0.45 2.8; 1275 418 42 13 -45 8 -1 0.45 2.8' }
    'install'       = @{ Art = 'kafka_hero_lace_walk.jpg';    Focus = '0.70,0.15'; Rings = '1365 440 340 56 3 14 1 0.32 4.4; 1360 300 210 37 5 18 -1 0.26 3.6; 1478 292 38 11 -20 9 -1 0.45 2.6' }
    'install_alt1'  = @{ Art = 'kafka_hero_lace_balcony.jpg'; Focus = '0.77,0.20'; Rings = '1565 540 220 38 -8 16 1 0.30 4.0; 1540 350 215 37 -10 20 -1 0.24 3.4' }
    'studio'        = @{ Art = 'kafka_hero_lace_mic.jpg';     Focus = '0.71,0.22'; Rings = '1340 570 320 52 8 13 1 0.32 4.4; 1320 420 260 45 -4 17 -1 0.26 3.6; 1605 445 70 20 -80 9 1 0.45 2.8; 1185 318 46 11 0 6 -1 0.5 2.6' }
    'studio_wow'    = @{ Art = 'kafka_hero_lace_finger.jpg';  Focus = '0.76,0.26'; Rings = '1410 700 390 64 -6 12 1 0.34 4.4; 1400 470 370 60 -2 15 -1 0.28 4.0; 1082 420 46 14 -5 7 1 0.5 2.8' }
    'studio_health' = @{ Art = 'kafka_hero_lace_exam.jpg';    Focus = '0.75,0.21'; Rings = '1450 655 285 50 4 14 1 0.32 4.4; 1455 480 270 46 5 18 -1 0.26 3.6; 1290 378 50 15 10 9 -1 0.45 2.8'; Spot = '1362 462 15; 1428,345 1416,370 1405,388 1394,404 1382,420 1372,438 1365,452' }
    'studio_models' = @{ Art = 'kafka_hero_lace_runway.jpg';  Focus = '0.75,0.14'; Rings = '1440 300 190 33 3 15 -1 0.28 3.6; 1440 440 260 44 -4 12 1 0.32 4.4; 1430 570 250 42 4 10 -1 0.3 4.0' }
}
# How far each layer moves with the mouse (art pixels): nearer layers move further. Kafka and both halves of her
# threads move together, so a thread never comes apart where it passes behind her.
# Her shadow sits between the backdrop and her; her rim light moves with her. The same depths set how much more
# each layer grows as the camera drifts in (Start-HeroDrift).
$script:HeroDepth = @(@('Plate', 4.0), @('Shade', 6.0), @('Dust', 7.0), @('Aura', 11.0), @('Back', 11.0), @('Fig', 11.0), @('Front', 11.0), @('Near', 20.0))
$script:heroSlots = @()
$script:heroTop = $null
$script:heroOld = $null
$script:heroShown = ''
$script:heroPick = @{}
$script:heroMotion = $false
$script:heroBitmaps = @{}
$script:heroBitmapOrder = New-Object Collections.ArrayList
$script:heroTilt = @(0.0, 0.0)
$script:heroTimer = $null
$script:heroVoice = 0.0
# Whether anyone can see the window. While nobody can (hidden to the tray, or minimised) everything that moves only
# for show is stopped: the hero, the screen's own show timers (Add-HeroTimer), its endless spins (Add-HeroSpin) and
# the kit's sheen layer, so an idle app costs next to nothing (Suspend-Hero, Resume-Hero).
$script:heroAwake = $true
$script:heroWatching = $false
$script:heroTimers = New-Object Collections.ArrayList
$script:heroSpins = New-Object Collections.ArrayList
# Shared inks: recolouring these recolours every thread at once (Set-HeroTint).
$script:heroInk = @{}
foreach ($inkName in 'Silk', 'Tail', 'Body', 'Head', 'Glow') { $script:heroInk[$inkName] = New-Object Windows.Media.SolidColorBrush }
$script:heroShadeInk = New-Object Windows.Media.SolidColorBrush(([Windows.Media.Color]::FromRgb(8, 0, 15)))
$script:heroShadeInk.Freeze()

function Write-HeroNote([string]$Kind, [string]$Text) {
    if ($env:KAFKA_UI_SHOT) { [Console]::Out.WriteLine("ui-$($Kind): $Text") }
}

function Set-HeroTint([string]$State) {
    $c = switch ($State) {
        'amber' { @('#F5B726', '#D97706', '#F59E0B', '#FFF4D6', '#FFD166') }
        'red'   { @('#FF4265', '#9F1239', '#E11D48', '#FFE1E7', '#FF6B86') }
        default { @('#E86AC8', '#C82E86', '#B44CFF', '#F2FCFF', '#3EE6FF') }
    }
    $i = 0
    foreach ($inkName in 'Silk', 'Tail', 'Body', 'Head', 'Glow') {
        $script:heroInk[$inkName].Color = [Windows.Media.ColorConverter]::ConvertFromString($c[$i]); $i++
    }
}
Set-HeroTint 'green'

function Test-HeroMotion {
    if ($env:KAFKA_UI_SHOT) { return $false }
    try { if (-not [Windows.SystemParameters]::ClientAreaAnimation) { return $false } } catch { }
    try { if (([Windows.Media.RenderCapability]::Tier -shr 16) -lt 1) { return $false } } catch { }
    return $true
}

function Get-HeroBitmap([string]$File) {
    if ($script:heroBitmaps.ContainsKey($File)) {
        $script:heroBitmapOrder.Remove($File)
        [void]$script:heroBitmapOrder.Add($File)
        return $script:heroBitmaps[$File]
    }
    $bmp = $null
    $path = Join-Path $Assets $File
    if (Test-Path -LiteralPath $path) {
        try {
            $bi = New-Object Windows.Media.Imaging.BitmapImage
            $bi.BeginInit()
            $bi.UriSource = New-Object Uri($path)
            $bi.CacheOption = [Windows.Media.Imaging.BitmapCacheOption]::OnLoad
            $bi.EndInit()
            $bi.Freeze()
            $bmp = $bi
        } catch { Write-HeroNote 'warn' "hero: $File did not load: $($_.Exception.Message)" }
    }
    if ($null -eq $bmp) { return $null }
    $script:heroBitmaps[$File] = $bmp
    [void]$script:heroBitmapOrder.Add($File)
    # Two heroes' worth of full-size pictures at most (about 50 MB); an older one loads again when it is needed
    while ($script:heroBitmapOrder.Count -gt 6) {
        $script:heroBitmaps.Remove($script:heroBitmapOrder[0])
        $script:heroBitmapOrder.RemoveAt(0)
    }
    return $bmp
}

function ConvertTo-HeroNumbers([string]$Text) {
    $inv = [Globalization.CultureInfo]::InvariantCulture
    return @($Text.Trim() -split '[\s,]+' | Where-Object { $_ } | ForEach-Object { [double]::Parse($_, $inv) })
}

function New-HeroEase([string]$Kind = 'Sine') {
    $e = if ($Kind -eq 'Cubic') { New-Object Windows.Media.Animation.CubicEase } else { New-Object Windows.Media.Animation.SineEase }
    $e.EasingMode = if ($Kind -eq 'Cubic') { [Windows.Media.Animation.EasingMode]::EaseOut } else { [Windows.Media.Animation.EasingMode]::EaseInOut }
    return $e
}

function New-HeroLoop([double]$From, [double]$To, [double]$Seconds, [bool]$Reverse) {
    $a = New-Object Windows.Media.Animation.DoubleAnimation($From, $To, [TimeSpan]::FromSeconds($Seconds))
    $a.RepeatBehavior = [Windows.Media.Animation.RepeatBehavior]::Forever
    if ($Reverse) { $a.AutoReverse = $true; $a.EasingFunction = New-HeroEase 'Sine' }
    return $a
}

function New-HeroGlow($Slot, [string]$Kind) {
    # Her outline, filled and blurred: a dark shadow cast down and to the right (Shade), or light in the threads'
    # colour round her, strongest at the top (Aura). The blur is drawn once and kept (BitmapCache): it only moves.
    $outer = New-Object Windows.Controls.Grid
    $outer.IsHitTestVisible = $false
    $blur = New-Object Windows.Media.Effects.BlurEffect
    $blur.Radius = if ($Kind -eq 'Shade') { 42 } else { 36 }
    $blur.RenderingBias = [Windows.Media.Effects.RenderingBias]::Performance
    $outer.Effect = $blur
    $cache = New-Object Windows.Media.BitmapCache
    $cache.RenderAtScale = 0.5
    $outer.CacheMode = $cache
    $fade = New-Object Windows.Controls.Grid
    if ($Kind -eq 'Aura') {
        $top = New-Object Windows.Media.LinearGradientBrush
        $top.StartPoint = New-Object Windows.Point(0, 0)
        $top.EndPoint = New-Object Windows.Point(0, 1)
        [void]$top.GradientStops.Add((New-Object Windows.Media.GradientStop([Windows.Media.Colors]::Black, 0.0)))
        [void]$top.GradientStops.Add((New-Object Windows.Media.GradientStop(([Windows.Media.Color]::FromArgb(64, 0, 0, 0)), 1.0)))
        $top.Freeze()
        $fade.OpacityMask = $top
    }
    $body = New-Object Windows.Shapes.Rectangle
    $body.Width = 1920; $body.Height = 1080
    $body.Fill = if ($Kind -eq 'Shade') { $script:heroShadeInk } else { $script:heroInk.Silk }
    $body.RenderTransform = if ($Kind -eq 'Shade') { New-Object Windows.Media.TranslateTransform(26, 16) } else { New-Object Windows.Media.TranslateTransform(0, -4) }
    [void]$fade.Children.Add($body)
    [void]$outer.Children.Add($fade)
    $Slot["$($Kind)Body"] = $body
    if ($Kind -eq 'Shade') { $outer.Opacity = 0.45 }
    return $outer
}

function New-HeroSlot {
    $view = New-Object Windows.Controls.Viewbox
    $view.Stretch = [Windows.Media.Stretch]::UniformToFill
    $view.HorizontalAlignment = [Windows.HorizontalAlignment]::Right
    $view.VerticalAlignment = [Windows.VerticalAlignment]::Center
    $view.Opacity = 0
    $root = New-Object Windows.Controls.Grid
    $root.Width = 1920; $root.Height = 1080
    $scale = New-Object Windows.Media.ScaleTransform(1.03, 1.03)
    $root.RenderTransform = $scale
    $view.Child = $root
    $slot = @{ View = $view; Root = $root; Scale = $scale; Id = ''; Art = $null; Speed = 1.0
               Clocks = (New-Object Collections.ArrayList); Swells = (New-Object Collections.ArrayList)
               Beats = (New-Object Collections.ArrayList) }
    # Backdrop, her shadow, far dust, her rim light, threads behind her, Kafka, threads in front, near dust, glitch
    foreach ($layerName in 'Plate', 'Shade', 'Dust', 'Aura', 'Back', 'Fig', 'Front', 'Near', 'Glitch') {
        if ($layerName -eq 'Plate' -or $layerName -eq 'Fig') {
            $el = New-Object Windows.Controls.Image
            $el.Stretch = [Windows.Media.Stretch]::Fill
            [Windows.Media.RenderOptions]::SetBitmapScalingMode($el, [Windows.Media.BitmapScalingMode]::HighQuality)
        } elseif ($layerName -eq 'Shade' -or $layerName -eq 'Aura') {
            $el = New-HeroGlow $slot $layerName
        } else {
            $el = New-Object Windows.Controls.Canvas
        }
        # Each layer grows about the camera's focus as it drifts in (by depth), then moves with the mouse
        $zoom = New-Object Windows.Media.ScaleTransform(1.0, 1.0)
        $shift = New-Object Windows.Media.TranslateTransform
        $move = New-Object Windows.Media.TransformGroup
        [void]$move.Children.Add($zoom)
        [void]$move.Children.Add($shift)
        $el.RenderTransform = $move
        [void]$root.Children.Add($el)
        $slot[$layerName] = $el
        $slot["$($layerName)Zoom"] = $zoom
        $slot["$($layerName)Shift"] = $shift
    }
    [void](Find-El 'HeroStage').Children.Add($view)
    return $slot
}

function Add-HeroRing($Slot, [string]$Def, [int]$Index, [bool]$Motion) {
    $v = @(ConvertTo-HeroNumbers $Def)
    if ($v.Count -lt 9) { return }
    $cx = $v[0]; $cy = $v[1]; $rx = $v[2]; $ry = $v[3]; $roll = $v[4]; $period = $v[5]; $dir = $v[6]; $frac = $v[7]; $width = $v[8]
    $geo = New-Object Windows.Media.EllipseGeometry((New-Object Windows.Point($cx, $cy)), $rx, $ry)
    $geo.Freeze()
    # The ring's true length, so that one glowing stretch goes round exactly once per turn
    $len = 0.0
    foreach ($fig in $geo.GetFlattenedPathGeometry(0.2, [Windows.Media.ToleranceType]::Absolute).Figures) {
        $prev = $fig.StartPoint
        foreach ($seg in $fig.Segments) {
            $pts = @()
            if ($seg -is [Windows.Media.PolyLineSegment]) { $pts = $seg.Points } elseif ($seg -is [Windows.Media.LineSegment]) { $pts = @($seg.Point) }
            foreach ($p in $pts) { $len += [Math]::Sqrt(($p.X - $prev.X) * ($p.X - $prev.X) + ($p.Y - $prev.Y) * ($p.Y - $prev.Y)); $prev = $p }
        }
        $s0 = $fig.StartPoint
        $len += [Math]::Sqrt(($s0.X - $prev.X) * ($s0.X - $prev.X) + ($s0.Y - $prev.Y) * ($s0.Y - $prev.Y))
    }
    if ($len -le 1) { $len = [Math]::PI * (3 * ($rx + $ry) - [Math]::Sqrt((3 * $rx + $ry) * ($rx + 3 * $ry))) }
    # Where the light starts, and where a still frame shows it: the head on the near side, just right of centre
    # (an ellipse's path starts at its right-most point and runs down through the near side first).
    $tailLen = $frac * $len
    $headAt = ((0.2 + 0.1 * $Index) % 1.0) * $len
    $phase = if ($dir -ge 0) { $headAt - $tailLen } else { $headAt }
    $pad = 30 + 8 * $width
    # The ring opens out a little with her voice (Set-HeroLook), about its own centre; both halves share it
    $swell = New-Object Windows.Media.ScaleTransform(1.0, 1.0, $cx, $cy)
    [void]$Slot.Swells.Add($swell)
    foreach ($half in 'Back', 'Front') {
        # The near half of a ring seen from a little above is its lower half: that half is drawn over Kafka,
        # the far half under her, and both fade to the same strength where they meet at the ring's ends.
        $layer = New-Object Windows.Controls.Canvas
        $layer.Width = $Slot.Root.Width; $layer.Height = $Slot.Root.Height
        $turn = New-Object Windows.Media.TransformGroup
        [void]$turn.Children.Add($swell)
        [void]$turn.Children.Add((New-Object Windows.Media.RotateTransform($roll, $cx, $cy)))
        $layer.RenderTransform = $turn
        $top = if ($half -eq 'Front') { $cy } else { $cy - $ry - $pad }
        $layer.Clip = New-Object Windows.Media.RectangleGeometry((New-Object Windows.Rect(($cx - $rx - $pad), $top, (2 * ($rx + $pad)), ($ry + $pad))))
        $fade = New-Object Windows.Media.LinearGradientBrush
        $fade.MappingMode = [Windows.Media.BrushMappingMode]::Absolute
        $fade.StartPoint = New-Object Windows.Point(($cx - $rx), $cy)
        $fade.EndPoint = New-Object Windows.Point(($cx + $rx), $cy)
        $mid = if ($half -eq 'Front') { 1.0 } else { 0.34 }
        foreach ($stop in @(@(0.0, 0.46), @(0.5, $mid), @(1.0, 0.46))) {
            $col = [Windows.Media.Color]::FromArgb([byte][Math]::Round(255 * $stop[1]), 255, 255, 255)
            [void]$fade.GradientStops.Add((New-Object Windows.Media.GradientStop($col, $stop[0])))
        }
        $layer.OpacityMask = $fade
        # The silk itself: a faint whole thread the light runs along
        $silk = New-Object Windows.Shapes.Path
        $silk.Data = $geo
        $silk.Stroke = $script:heroInk.Silk
        $silk.StrokeThickness = [Math]::Max(1.2, $width * 0.4)
        $silk.Opacity = 0.28
        [void]$layer.Children.Add($silk)
        # The light: a soft glow, a long magenta tail, a violet body and a white-hot head, leading edges together.
        # Both halves draw the same strokes, so the light passes from one to the other unchanged at the ends.
        $runs = @(
            @{ Ink = 'Glow'; Op = 0.5;  W = $width * 2.6;  L = $frac * 0.24; Blur = $width * 2.2 },
            @{ Ink = 'Tail'; Op = 0.6;  W = $width * 0.85; L = $frac },
            @{ Ink = 'Body'; Op = 0.88; W = $width;        L = $frac * 0.6 },
            @{ Ink = 'Head'; Op = 1.0;  W = $width * 1.25; L = $frac * 0.1 }
        )
        foreach ($run in $runs) {
            $L = $run.L * $len
            $w = $run.W
            $p = New-Object Windows.Shapes.Path
            $p.Data = $geo
            $p.Stroke = $script:heroInk[$run.Ink]
            $p.StrokeThickness = $w
            $p.Opacity = $run.Op
            $p.StrokeDashCap = [Windows.Media.PenLineCap]::Round
            $dash = New-Object Windows.Media.DoubleCollection
            [void]$dash.Add($L / $w)
            [void]$dash.Add([Math]::Max(0.01, ($len - $L) / $w))
            $p.StrokeDashArray = $dash
            if ($run.Blur) {
                $soft = New-Object Windows.Media.Effects.BlurEffect
                $soft.Radius = $run.Blur
                $soft.RenderingBias = [Windows.Media.Effects.RenderingBias]::Performance
                $p.Effect = $soft
            }
            $lead = if ($dir -ge 0) { $tailLen - $L } else { 0.0 }
            $from = (-$phase - $lead) / $w
            $to = $from - ($dir * $len / $w)
            if ($Motion) {
                # One clock per stroke, kept so that her voice can change how fast the light runs (Set-HeroLook)
                $clock = (New-HeroLoop $from $to $period $false).CreateClock()
                $p.ApplyAnimationClock([Windows.Shapes.Shape]::StrokeDashOffsetProperty, $clock)
                [void]$Slot.Clocks.Add($clock)
            } else {
                $p.StrokeDashOffset = $from
            }
            [void]$layer.Children.Add($p)
        }
        [void]$Slot[$half].Children.Add($layer)
    }
}

function Add-HeroMotes($Slot, [string]$Id, [double]$W, [double]$H, [bool]$Motion, [bool]$Layered) {
    # Dust in the light: small sparks behind her, a few big soft ones floating in front
    $seed = 7
    foreach ($ch in $Id.ToCharArray()) { $seed = ($seed * 31 + [int]$ch) % 1000003 }
    $rnd = New-Object Random($seed)
    for ($i = 0; $i -lt 18; $i++) {
        $near = ($i % 3 -eq 0) -and $Layered
        $size = if ($near) { 18 + 30 * $rnd.NextDouble() } else { 5 + 7 * $rnd.NextDouble() }
        $hue = if ($rnd.NextDouble() -lt 0.55) { 'FF7AD9' } else { '8FEFFF' }
        $g = New-Object Windows.Media.RadialGradientBrush
        [void]$g.GradientStops.Add((New-Object Windows.Media.GradientStop(([Windows.Media.ColorConverter]::ConvertFromString("#FF$hue")), 0.0)))
        [void]$g.GradientStops.Add((New-Object Windows.Media.GradientStop(([Windows.Media.ColorConverter]::ConvertFromString("#00$hue")), 1.0)))
        $dot = New-Object Windows.Shapes.Ellipse
        $dot.Width = $size; $dot.Height = $size
        $dot.Fill = $g
        $dot.IsHitTestVisible = $false
        $op = if ($near) { 0.12 + 0.14 * $rnd.NextDouble() } else { 0.35 + 0.45 * $rnd.NextDouble() }
        $dot.Opacity = $op
        [Windows.Controls.Canvas]::SetLeft($dot, $W * (0.54 + 0.44 * $rnd.NextDouble()))
        [Windows.Controls.Canvas]::SetTop($dot, $H * (0.06 + 0.88 * $rnd.NextDouble()))
        $move = New-Object Windows.Media.TranslateTransform
        $dot.RenderTransform = $move
        $layer = if ($near) { $Slot.Near } else { $Slot.Dust }
        [void]$layer.Children.Add($dot)
        if ($Motion) {
            $rise = -(40 + 110 * $rnd.NextDouble())
            $move.BeginAnimation([Windows.Media.TranslateTransform]::YProperty, (New-HeroLoop 0 $rise (9 + 12 * $rnd.NextDouble()) $true))
            $sway = 8 + 22 * $rnd.NextDouble()
            $move.BeginAnimation([Windows.Media.TranslateTransform]::XProperty, (New-HeroLoop (-$sway) $sway (5 + 7 * $rnd.NextDouble()) $true))
            if (-not $near) {
                $dot.BeginAnimation([Windows.UIElement]::OpacityProperty, (New-HeroLoop ($op * 0.35) $op (2.5 + 4 * $rnd.NextDouble()) $true))
            }
        }
    }
}

function New-HeroBeat([object[]]$Frames, [double]$Seconds) {
    # One beat as key frames (share of the beat, value), repeated for ever
    $k = New-Object Windows.Media.Animation.DoubleAnimationUsingKeyFrames
    $k.Duration = New-Object Windows.Duration([TimeSpan]::FromSeconds($Seconds))
    $k.RepeatBehavior = [Windows.Media.Animation.RepeatBehavior]::Forever
    foreach ($f in $Frames) {
        $time = [Windows.Media.Animation.KeyTime]::FromPercent([double]$f[0])
        [void]$k.KeyFrames.Add((New-Object Windows.Media.Animation.LinearDoubleKeyFrame([double]$f[1], $time)))
    }
    return $k
}

function Add-HeroSpot($Slot, [string]$Def, [bool]$Motion) {
    # A heartbeat on her (HeroSpec Spot): light runs along a path to a point that glows twice a beat and sends out a
    # ripple. It is drawn in the front layer, which moves with her, so it stays on the spot it marks.
    $parts = @($Def -split ';' | Where-Object { $_.Trim() })
    $b = @(ConvertTo-HeroNumbers $parts[0])
    if ($b.Count -lt 3) { return }
    $cx = $b[0]; $cy = $b[1]; $r = $b[2]
    $beat = 1.0   # seconds per beat at rest (60 a minute); Set-HeroLook speeds it up with her voice
    $layer = New-Object Windows.Controls.Canvas
    $layer.Width = $Slot.Root.Width; $layer.Height = $Slot.Root.Height
    $layer.IsHitTestVisible = $false
    $v = if ($parts.Count -gt 1) { @(ConvertTo-HeroNumbers $parts[1]) } else { @() }
    if ($v.Count -ge 4) {
        $fig = New-Object Windows.Media.PathFigure
        $fig.StartPoint = New-Object Windows.Point($v[0], $v[1])
        $line = New-Object Windows.Media.PolyLineSegment
        $len = 0.0
        for ($k = 2; $k + 1 -lt $v.Count; $k += 2) {
            [void]$line.Points.Add((New-Object Windows.Point($v[$k], $v[$k + 1])))
            $len += [Math]::Sqrt(($v[$k] - $v[$k - 2]) * ($v[$k] - $v[$k - 2]) + ($v[$k + 1] - $v[$k - 1]) * ($v[$k + 1] - $v[$k - 1]))
        }
        [void]$fig.Segments.Add($line)
        $geo = New-Object Windows.Media.PathGeometry
        [void]$geo.Figures.Add($fig)
        $geo.Freeze()
        $L = [Math]::Min(70.0, $len * 0.35)   # the length of the running light
        foreach ($run in @(@{ Ink = 'Glow'; W = 9.0; Op = 0.55; Blur = 6.0 }, @{ Ink = 'Head'; W = 3.0; Op = 0.95; Blur = 0.0 })) {
            $p = New-Object Windows.Shapes.Path
            $p.Data = $geo
            $p.Stroke = $script:heroInk[$run.Ink]
            $p.StrokeThickness = $run.W
            $p.Opacity = $run.Op
            $p.StrokeDashCap = [Windows.Media.PenLineCap]::Round
            $dash = New-Object Windows.Media.DoubleCollection
            [void]$dash.Add($L / $run.W)
            [void]$dash.Add(($len + $L) / $run.W)
            $p.StrokeDashArray = $dash
            if ($run.Blur -gt 0) {
                $soft = New-Object Windows.Media.Effects.BlurEffect
                $soft.Radius = $run.Blur
                $soft.RenderingBias = [Windows.Media.Effects.RenderingBias]::Performance
                $p.Effect = $soft
            }
            if ($Motion) {
                # From just before the path's start to its end, quickening as it nears the heart: it arrives on the beat
                $a = New-Object Windows.Media.Animation.DoubleAnimation(($L / $run.W), (-$len / $run.W), [TimeSpan]::FromSeconds($beat))
                $a.RepeatBehavior = [Windows.Media.Animation.RepeatBehavior]::Forever
                $e = New-Object Windows.Media.Animation.QuadraticEase
                $e.EasingMode = [Windows.Media.Animation.EasingMode]::EaseIn
                $a.EasingFunction = $e
                $clock = $a.CreateClock()
                $p.ApplyAnimationClock([Windows.Shapes.Shape]::StrokeDashOffsetProperty, $clock)
                [void]$Slot.Beats.Add($clock)
            } else {
                $p.StrokeDashOffset = -0.6 * $len / $run.W   # a still frame shows the light most of the way down
            }
            [void]$layer.Children.Add($p)
        }
    }
    # The glow on the point: white at the heart of it, the threads' cyan round it
    $g = New-Object Windows.Media.RadialGradientBrush
    foreach ($stop in @(@('#F2FFFFFF', 0.0), @('#CC8FEFFF', 0.3), @('#558FEFFF', 0.62), @('#008FEFFF', 1.0))) {
        [void]$g.GradientStops.Add((New-Object Windows.Media.GradientStop(([Windows.Media.ColorConverter]::ConvertFromString($stop[0])), $stop[1])))
    }
    $dot = New-Object Windows.Shapes.Ellipse
    $dot.Width = 3 * $r; $dot.Height = 3 * $r
    $dot.Fill = $g
    [Windows.Controls.Canvas]::SetLeft($dot, $cx - 1.5 * $r)
    [Windows.Controls.Canvas]::SetTop($dot, $cy - 1.5 * $r)
    if ($Motion) {
        $clock = (New-HeroBeat @(@(0.0, 0.2), @(0.07, 0.95), @(0.18, 0.4), @(0.27, 0.8), @(0.5, 0.2), @(1.0, 0.2)) $beat).CreateClock()
        $dot.ApplyAnimationClock([Windows.UIElement]::OpacityProperty, $clock)
        [void]$Slot.Beats.Add($clock)
        # The ripple: a thin ring that opens out from the point and fades on each beat
        $ring = New-Object Windows.Shapes.Ellipse
        $ring.Width = 2 * $r; $ring.Height = 2 * $r
        $ring.Stroke = $script:heroInk.Head
        $ring.StrokeThickness = 2
        $ring.RenderTransformOrigin = New-Object Windows.Point(0.5, 0.5)
        $grow = New-Object Windows.Media.ScaleTransform(1.0, 1.0)
        $ring.RenderTransform = $grow
        [Windows.Controls.Canvas]::SetLeft($ring, $cx - $r)
        [Windows.Controls.Canvas]::SetTop($ring, $cy - $r)
        $size = @(@(0.0, 0.8), @(0.07, 1.0), @(0.6, 2.6), @(1.0, 2.6))
        foreach ($prop in [Windows.Media.ScaleTransform]::ScaleXProperty, [Windows.Media.ScaleTransform]::ScaleYProperty) {
            $clock = (New-HeroBeat $size $beat).CreateClock()
            $grow.ApplyAnimationClock($prop, $clock)
            [void]$Slot.Beats.Add($clock)
        }
        $clock = (New-HeroBeat @(@(0.0, 0.0), @(0.07, 0.7), @(0.6, 0.0), @(1.0, 0.0)) $beat).CreateClock()
        $ring.ApplyAnimationClock([Windows.UIElement]::OpacityProperty, $clock)
        [void]$Slot.Beats.Add($clock)
        [void]$layer.Children.Add($ring)
    } else {
        $dot.Opacity = 0.55
    }
    [void]$layer.Children.Add($dot)
    [void]$Slot.Front.Children.Add($layer)
}

function Start-HeroDrift($Slot, [bool]$Motion) {
    # The slow camera move: in towards her face and back out, about a minute for the round trip. Each layer
    # grows a little more the nearer it is, all on the same beat, so near things pass far ones as the camera moves.
    Stop-HeroDrift $Slot
    if (-not $Motion) { return }
    foreach ($prop in [Windows.Media.ScaleTransform]::ScaleXProperty, [Windows.Media.ScaleTransform]::ScaleYProperty) {
        $Slot.Scale.BeginAnimation($prop, (New-HeroLoop 1.03 1.075 27 $true))
        foreach ($depth in $script:HeroDepth) {
            $Slot["$($depth[0])Zoom"].BeginAnimation($prop, (New-HeroLoop 1.0 (1.0 + 0.002 * $depth[1]) 27 $true))
        }
    }
}

function Stop-HeroDrift($Slot) {
    foreach ($prop in [Windows.Media.ScaleTransform]::ScaleXProperty, [Windows.Media.ScaleTransform]::ScaleYProperty) {
        $Slot.Scale.BeginAnimation($prop, $null)
        $Slot.Scale.SetValue($prop, 1.03)
        foreach ($depth in $script:HeroDepth) {
            $Slot["$($depth[0])Zoom"].BeginAnimation($prop, $null)
            $Slot["$($depth[0])Zoom"].SetValue($prop, 1.0)
        }
    }
}

function Stop-HeroClocks($Slot) {
    # Stop the light running round a slot's threads (a clock left running would go on after its thread is gone)
    foreach ($clock in @($Slot.Clocks) + @($Slot.Beats)) { try { $clock.Controller.Remove() } catch { } }
    $Slot.Clocks.Clear()
    $Slot.Beats.Clear()
    $Slot.Swells.Clear()
}

function Clear-HeroSlot($Slot) {
    if ($null -eq $Slot) { return }
    Stop-HeroClocks $Slot
    foreach ($layerName in 'Dust', 'Back', 'Front', 'Near', 'Glitch') { $Slot[$layerName].Children.Clear() }
    Stop-HeroDrift $Slot
    $Slot.View.BeginAnimation([Windows.UIElement]::OpacityProperty, $null)
    $Slot.View.Opacity = 0
    $Slot.Id = ''
}

function Set-HeroSlot($Slot, [string]$Id, [bool]$Motion) {
    $spec = $script:HeroSpec[$Id]
    Stop-HeroClocks $Slot
    foreach ($layerName in 'Dust', 'Back', 'Front', 'Near', 'Glitch') { $Slot[$layerName].Children.Clear() }
    $art = Get-HeroBitmap $spec.Art
    if ($null -eq $art) { $art = Get-HeroBitmap 'kafka_hero.png' }
    $clean = Get-HeroBitmap ($spec.Art -replace '\.jpg$', '_clean.jpg')
    $mask = Get-HeroBitmap ($spec.Art -replace '\.jpg$', '_mask.png')
    $W = 1920.0; $H = 1080.0
    if ($art) { $W = [double]$art.PixelWidth; $H = [double]$art.PixelHeight }
    $Slot.Root.Width = $W; $Slot.Root.Height = $H
    $layered = [bool]($art -and $clean -and $mask -and $clean.PixelWidth -eq $art.PixelWidth -and $mask.PixelWidth -eq $art.PixelWidth)
    if ($layered) {
        $outline = New-Object Windows.Media.ImageBrush($mask)
        $outline.Freeze()
        $Slot.Plate.Source = $clean
        $Slot.Fig.Source = $art
        $Slot.Fig.OpacityMask = $outline
        $Slot.Fig.Visibility = [Windows.Visibility]::Visible
        foreach ($glow in 'Shade', 'Aura') {
            $Slot["$($glow)Body"].Width = $W; $Slot["$($glow)Body"].Height = $H
            $Slot["$($glow)Body"].OpacityMask = $outline
            $Slot[$glow].Visibility = [Windows.Visibility]::Visible
        }
    } else {
        $Slot.Plate.Source = $art
        $Slot.Fig.Source = $null
        $Slot.Fig.OpacityMask = $null
        $Slot.Fig.Visibility = [Windows.Visibility]::Collapsed
        foreach ($glow in 'Shade', 'Aura') {
            $Slot["$($glow)Body"].OpacityMask = $null
            $Slot[$glow].Visibility = [Windows.Visibility]::Collapsed
        }
    }
    $f = @(ConvertTo-HeroNumbers $spec.Focus)
    if ($f.Count -ge 2) {
        $Slot.Scale.CenterX = $f[0] * $W; $Slot.Scale.CenterY = $f[1] * $H
        foreach ($depth in $script:HeroDepth) { $z = $Slot["$($depth[0])Zoom"]; $z.CenterX = $f[0] * $W; $z.CenterY = $f[1] * $H }
    }
    if ($layered -and $spec.Rings) {
        $i = 0
        foreach ($ring in @($spec.Rings -split ';' | Where-Object { $_.Trim() })) { Add-HeroRing $Slot $ring $i $Motion; $i++ }
    }
    if ($layered -and $spec.Spot) { Add-HeroSpot $Slot $spec.Spot $Motion }
    Add-HeroMotes $Slot $Id $W $H $Motion $layered
    Start-HeroDrift $Slot $Motion
    Set-HeroLook $Slot $false
    $Slot.Id = $Id
    $Slot.Art = $art
    return $layered
}

function Start-HeroGlitch($Slot, $Art) {
    # Two quick frames of torn tape (horizontal slices knocked sideways, a cyan and a magenta scan line) while
    # the new picture fades in: two flashes inside 0.3 seconds, then nothing (under three a second).
    $g = $Slot.Glitch
    $g.Children.Clear()
    if ($null -eq $Art) { return }
    $W = $Slot.Root.Width; $H = $Slot.Root.Height
    $rnd = New-Object Random(([int]$H + $script:heroShown.Length * 977))
    for ($i = 0; $i -lt 6; $i++) {
        $sy = ($H - 90) * $rnd.NextDouble()
        $sh = 10 + 60 * $rnd.NextDouble()
        $slice = New-Object Windows.Shapes.Rectangle
        $slice.Width = $W; $slice.Height = $sh
        $b = New-Object Windows.Media.ImageBrush($Art)
        $b.ViewboxUnits = [Windows.Media.BrushMappingMode]::RelativeToBoundingBox
        $b.Viewbox = New-Object Windows.Rect(0, ($sy / $H), 1, ($sh / $H))
        $slice.Fill = $b
        [Windows.Controls.Canvas]::SetLeft($slice, ((($i % 2) * 2 - 1) * (14 + 46 * $rnd.NextDouble())))
        [Windows.Controls.Canvas]::SetTop($slice, $sy)
        [void]$g.Children.Add($slice)
        $line = New-Object Windows.Shapes.Rectangle
        $line.Width = $W; $line.Height = 2
        # Its own brush in the halo's colour: the shared Glow ink is dimmed at rest (Set-HeroLook)
        $line.Fill = if ($i % 2) { New-Object Windows.Media.SolidColorBrush($script:heroInk.Glow.Color) } else { $script:heroInk.Tail }
        $line.Opacity = 0.7
        [Windows.Controls.Canvas]::SetTop($line, $sy)
        [void]$g.Children.Add($line)
    }
    $k = New-Object Windows.Media.Animation.DoubleAnimationUsingKeyFrames
    foreach ($frame in @(@(0.0, 0), @(0.9, 80), @(0.0, 150), @(0.7, 210), @(0.0, 280))) {
        [void]$k.KeyFrames.Add((New-Object Windows.Media.Animation.DiscreteDoubleKeyFrame($frame[0], [Windows.Media.Animation.KeyTime]::FromTimeSpan([TimeSpan]::FromMilliseconds($frame[1])))))
    }
    $g.BeginAnimation([Windows.UIElement]::OpacityProperty, $k)
}

function Start-HeroLens {
    # The frosted glass on the left blurs a live copy of the stage under it: the same picture, zoom, fades and
    # threads, lined up exactly. (The copy reaches past the glass on every side so the blur has no dark rim.)
    $lens = Find-El 'HeroLens'
    if ($null -eq $lens -or $null -ne $lens.Fill) { return }
    $brush = New-Object Windows.Media.VisualBrush
    $brush.Visual = Find-El 'HeroStage'
    $brush.ViewboxUnits = [Windows.Media.BrushMappingMode]::Absolute
    $brush.Stretch = [Windows.Media.Stretch]::Fill
    $lens.Fill = $brush
    $lens.Add_SizeChanged({ Update-HeroLens })
    Update-HeroLens
}

function Update-HeroLens {
    try {
        $lens = Find-El 'HeroLens'
        if ($null -eq $lens -or $null -eq $lens.Fill -or $lens.ActualWidth -le 0) { return }
        $p = $lens.TranslatePoint((New-Object Windows.Point(0, 0)), (Find-El 'HeroStage'))
        $lens.Fill.Viewbox = New-Object Windows.Rect($p.X, $p.Y, $lens.ActualWidth, $lens.ActualHeight)
    } catch { }
}

function Get-HeroPick([string]$Id) {
    # The scene this window shows for a screen: the main one or one of its alternates whose art is on disk (the
    # downloader runs before the kit is installed and only has the main art). The screenshot runs always take the
    # main one, so the pictures CI checks stay the same, unless the run names one of the screen's alternates
    # (KAFKA_UI_HERO = '<id>_altN') to check that scene in the window too.
    if ($script:heroPick.ContainsKey($Id)) { return $script:heroPick[$Id] }
    $pick = $Id
    $want = [string]$env:KAFKA_UI_HERO
    if ($want -and $want -match ('^' + [regex]::Escape($Id) + '_alt\d+$') -and $script:HeroSpec.ContainsKey($want)) {
        $pick = $want
    } elseif (-not $env:KAFKA_UI_SHOT) {
        $alts = @($script:HeroSpec.Keys | Where-Object { $_ -match ('^' + [regex]::Escape($Id) + '_alt\d+$') } | Sort-Object |
            Where-Object { Test-Path -LiteralPath (Join-Path $Assets $script:HeroSpec[$_].Art) })
        if ($alts.Count -gt 0) {
            $all = @($Id) + $alts
            $pick = $all[(Get-Random -Maximum $all.Count)]
        }
    }
    $script:heroPick[$Id] = $pick
    return $pick
}

function Show-Hero([string]$Id) {
    try {
        if (-not $script:HeroSpec.ContainsKey($Id) -or $Id -eq $script:heroShown) { return }
        if ($script:heroSlots.Count -eq 0) {
            $script:heroMotion = Test-HeroMotion
            $script:heroSlots = @((New-HeroSlot), (New-HeroSlot))
            Start-HeroLens
            Start-HeroParallax
            Watch-HeroWindow
            Update-HeroSheen
        }
        $old = $script:heroTop
        $new = if ([object]::ReferenceEquals($old, $script:heroSlots[0])) { $script:heroSlots[1] } else { $script:heroSlots[0] }
        # A tab change while the last fade is still running: the picture under the fade goes now, so the one fading
        # in is made whole first (otherwise the window would dim for a moment)
        if ($script:heroOld -and -not [object]::ReferenceEquals($script:heroOld, $old)) { Clear-HeroSlot $script:heroOld }
        $script:heroOld = $null
        if ($old) { $old.View.BeginAnimation([Windows.UIElement]::OpacityProperty, $null); $old.View.Opacity = 1 }
        $pick = Get-HeroPick $Id
        # (a scene shown while nobody can see the window starts still; Resume-Hero sets it moving)
        $layered = Set-HeroSlot $new $pick ($script:heroMotion -and $script:heroAwake)
        # The new picture starts at the same mouse tilt as the one it replaces
        if ($script:heroMotion) { Set-HeroShift $new $script:heroTilt[0] $script:heroTilt[1] $false }
        $script:heroShown = $Id
        $script:heroTop = $new
        $stage = Find-El 'HeroStage'
        [void]$stage.Children.Remove($new.View)
        [void]$stage.Children.Add($new.View)
        $new.View.BeginAnimation([Windows.UIElement]::OpacityProperty, $null)
        if ($null -ne $old -and $script:heroMotion) {
            $script:heroOld = $old
            $in = New-Object Windows.Media.Animation.DoubleAnimation(0.0, 1.0, [TimeSpan]::FromMilliseconds(460))
            $in.EasingFunction = New-HeroEase 'Cubic'
            $in.Add_Completed({
                # A quicker tab change may have started another fade: the old picture goes only once the top one is whole
                if ($script:heroTop -and $script:heroTop.View.Opacity -lt 0.999) { return }
                if ($script:heroOld -and -not [object]::ReferenceEquals($script:heroOld, $script:heroTop)) { Clear-HeroSlot $script:heroOld }
                $script:heroOld = $null
            })
            $new.View.BeginAnimation([Windows.UIElement]::OpacityProperty, $in)
            Start-HeroGlitch $new $new.Art
        } else {
            $new.View.Opacity = 1
            Clear-HeroSlot $old
        }
        Write-HeroNote 'info' ("hero $Id " + $(if ($layered) { '3d' } else { 'flat' }) + $(if ($pick -ne $Id) { " ($pick)" } else { '' }))
    } catch {
        Write-HeroNote 'warn' "hero: $($_.Exception.Message) (line $($_.InvocationInfo.ScriptLineNumber))"
    }
}

function Get-HeroLook([double]$Voice) {
    # How the threads look for a voice of 0 (at rest) to 1 (speaking loudly)
    return @{
        Threads = 0.5 + 0.5 * $Voice    # both halves of every thread
        Glow    = 0.28 + 0.72 * $Voice  # the soft halo round the light
        Swell   = 1.0 + 0.05 * $Voice   # the rings open out
        Speed   = 0.45 + 1.4 * $Voice   # how fast the light runs, against the seconds per turn in HeroSpec
        Dust    = 0.6 + 0.4 * $Voice
        Aura    = 0.45 + 0.35 * $Voice  # her rim light
    }
}

function Set-HeroLook($Slot, [bool]$Ease) {
    # Show the current voice level on a slot's threads: eased over a moment while she speaks, at once for a new picture
    if ($null -eq $Slot) { return }
    $look = Get-HeroLook $script:heroVoice
    $targets = @(
        @($Slot.Back, [Windows.UIElement]::OpacityProperty, $look.Threads),
        @($Slot.Front, [Windows.UIElement]::OpacityProperty, $look.Threads),
        @($Slot.Dust, [Windows.UIElement]::OpacityProperty, $look.Dust),
        @($Slot.Aura, [Windows.UIElement]::OpacityProperty, $look.Aura),
        @($script:heroInk.Glow, [Windows.Media.Brush]::OpacityProperty, $look.Glow)
    )
    foreach ($swell in $Slot.Swells) {
        $targets += , @($swell, [Windows.Media.ScaleTransform]::ScaleXProperty, $look.Swell)
        $targets += , @($swell, [Windows.Media.ScaleTransform]::ScaleYProperty, $look.Swell)
    }
    foreach ($t in $targets) {
        if ($Ease -and $script:heroMotion) {
            $t[0].BeginAnimation($t[1], (New-Object Windows.Media.Animation.DoubleAnimation([double]$t[2], [TimeSpan]::FromMilliseconds(120))))
        } else {
            $t[0].BeginAnimation($t[1], $null)
            $t[0].SetValue($t[1], [double]$t[2])
        }
    }
    # Every stroke's clock gets the same speed on the same frame, so the two halves of a thread stay together
    $speed = [Math]::Round($look.Speed, 2)
    if (-not $Ease -or [Math]::Abs($speed - $Slot.Speed) -ge 0.03) {
        foreach ($clock in $Slot.Clocks) { try { $clock.Controller.SpeedRatio = $speed } catch { } }
        $pulse = [Math]::Round(1.0 + 0.5 * $script:heroVoice, 2)   # a heart that races a little while she speaks
        foreach ($clock in $Slot.Beats) { try { $clock.Controller.SpeedRatio = $pulse } catch { } }
        $Slot.Speed = $speed
    }
}

function Set-HeroVoice([double]$Level) {
    # Kafka's voice, 0 (silent) to 1 (loud), from Voice Studio's timer: the threads rise with it quickly and
    # settle back slowly, the way a light follows a sound
    # With Windows' animations off the threads stay at rest: they would otherwise jump 15 times a second
    if (-not $script:heroMotion) { return }
    $Level = [Math]::Max(0.0, [Math]::Min(1.0, $Level))
    $before = $script:heroVoice
    $k = if ($Level -gt $before) { 0.55 } else { 0.2 }
    $script:heroVoice = $before + ($Level - $before) * $k
    if ($script:heroVoice -lt 0.005) { $script:heroVoice = 0.0 }
    if ([Math]::Abs($script:heroVoice - $before) -lt 0.002) { return }
    Set-HeroLook $script:heroTop $true
}

function Set-HeroShift($Slot, [double]$Nx, [double]$Ny, [bool]$Ease) {
    # Move each layer by its depth for a mouse tilt of -1..1 on each axis: gently, or at once for a new picture
    foreach ($depth in $script:HeroDepth) {
        $t = $Slot["$($depth[0])Shift"]
        foreach ($axis in @(@([Windows.Media.TranslateTransform]::XProperty, (-$Nx * $depth[1])), @([Windows.Media.TranslateTransform]::YProperty, (-$Ny * $depth[1] * 0.6)))) {
            if ($Ease) {
                $a = New-Object Windows.Media.Animation.DoubleAnimation([double]$axis[1], [TimeSpan]::FromMilliseconds(900))
                $a.EasingFunction = New-HeroEase 'Cubic'
                $t.BeginAnimation($axis[0], $a)
            } else {
                $t.BeginAnimation($axis[0], $null)
                $t.SetValue($axis[0], [double]$axis[1])
            }
        }
    }
}

function Update-HeroParallax {
    try {
        if (-not $script:heroMotion -or -not $script:heroTop) { return }
        $stage = Find-El 'HeroStage'
        # The stage itself ignores the mouse (it lies under the controls), so ask the window where the pointer is
        if ($stage.ActualWidth -le 0 -or -not $window.IsMouseOver) { $nx = 0.0; $ny = 0.0 } else {
            $pos = [Windows.Input.Mouse]::GetPosition($stage)
            $nx = [Math]::Max(-1.0, [Math]::Min(1.0, ($pos.X / $stage.ActualWidth - 0.62) * 2.4))
            $ny = [Math]::Max(-1.0, [Math]::Min(1.0, ($pos.Y / $stage.ActualHeight - 0.5) * 2.0))
        }
        if ([Math]::Abs($nx - $script:heroTilt[0]) -lt 0.02 -and [Math]::Abs($ny - $script:heroTilt[1]) -lt 0.02) { return }
        $script:heroTilt = @($nx, $ny)
        Set-HeroShift $script:heroTop $nx $ny $true
    } catch { }
}

function Start-HeroParallax {
    if (-not $script:heroMotion) { return }
    $script:heroTimer = New-Object Windows.Threading.DispatcherTimer
    $script:heroTimer.Interval = [TimeSpan]::FromMilliseconds(90)
    $script:heroTimer.Add_Tick({ Update-HeroParallax })
    if ($script:heroAwake) { $script:heroTimer.Start() }
}

function Watch-HeroWindow {
    # Nothing moves while nobody can see it: hooked once, whether or not the hero itself moves (the screen's show
    # timers and spins run with Windows' animations off too)
    if ($script:heroWatching) { return }
    $script:heroWatching = $true
    $window.Add_StateChanged({ Update-HeroAwake })
    $window.Add_IsVisibleChanged({ Update-HeroAwake })
}

function Update-HeroAwake {
    # Seen means shown and not minimised: a window brought back from the tray while still minimised stays asleep
    if ($window.IsVisible -and $window.WindowState -ne [Windows.WindowState]::Minimized) { Resume-Hero } else { Suspend-Hero }
}

function Add-HeroTimer($ShowTimer) {
    # A screen's own timer for show (logo glitch, equalizer, glow pulse): it runs only while the window can be seen
    [void]$script:heroTimers.Add($ShowTimer)
    Watch-HeroWindow
    if ($script:heroAwake) { $ShowTimer.Start() }
}

function Add-HeroSpin($Target, $Property, $Animation) {
    # A screen's endless animation (the portrait rings): taken off while nobody can see the window, begun again after
    if ($null -eq $Target) { return }
    [void]$script:heroSpins.Add(@($Target, $Property, $Animation))
    Watch-HeroWindow
    if ($script:heroAwake) { $Target.BeginAnimation($Property, $Animation) }
}

function Update-HeroSheen {
    # The kit's sheen (KSheenLayer) runs while its layer is visible: it shows only while the window can be seen and
    # Windows' animations are on (so the screenshot runs, which turn motion off, stay still)
    $layer = Find-El 'SheenLayer'
    if ($null -eq $layer) { return }
    $layer.Visibility = if ($script:heroAwake -and $script:heroMotion) { [Windows.Visibility]::Visible } else { [Windows.Visibility]::Collapsed }
}

function Suspend-Hero {
    if (-not $script:heroAwake) { return }
    $script:heroAwake = $false
    foreach ($showTimer in @($script:heroTimers)) { try { $showTimer.Stop() } catch { } }
    foreach ($spin in @($script:heroSpins)) { try { $spin[0].BeginAnimation($spin[1], $null) } catch { } }
    try { Update-HeroSheen } catch { }
    try {
        if ($script:heroTimer) { $script:heroTimer.Stop() }
        if ($script:heroMotion) {
            foreach ($slot in $script:heroSlots) {
                Stop-HeroClocks $slot
                foreach ($layerName in 'Dust', 'Back', 'Front', 'Near', 'Glitch') { $slot[$layerName].Children.Clear() }
                Stop-HeroDrift $slot
            }
        }
    } catch { }
}

function Resume-Hero {
    if ($script:heroAwake) { return }
    $script:heroAwake = $true
    foreach ($spin in @($script:heroSpins)) { try { $spin[0].BeginAnimation($spin[1], $spin[2]) } catch { } }
    foreach ($showTimer in @($script:heroTimers)) { try { $showTimer.Start() } catch { } }
    try { Update-HeroSheen } catch { }
    try {
        # The same scene again (an alternate stays itself), rebuilt moving
        if ($script:heroMotion -and $script:heroTop -and $script:heroShown) {
            [void](Set-HeroSlot $script:heroTop (Get-HeroPick $script:heroShown) $true)
        }
        if ($script:heroTimer) { $script:heroTimer.Start() }
    } catch { }
}
# HERO:END
Show-Hero 'install'
$avBmp = Load-Bitmap $AvatarPath
if ($avBmp) { (Find-El 'AvatarImg').Source = $avBmp }
$icoBmp = Load-Bitmap (Join-Path $Assets 'kafka_app.ico')
if (-not $icoBmp) { $icoBmp = Load-Bitmap (Join-Path $Assets 'kafka_ring_green.png') }
if ($icoBmp) { $window.Icon = $icoBmp }
$logoBmp     = Load-Bitmap $LogoPath
$logoCyanBmp = Load-Bitmap (Join-Path $Assets 'tjx_logo_cyan.png')
$logoMagBmp  = Load-Bitmap (Join-Path $Assets 'tjx_logo_mag.png')
if ($logoBmp) {
    (Find-El 'LogoBase').Source = $logoBmp
    (Find-El 'LogoTear').Source = $logoBmp
    (Find-El 'LogoCyan').Source = if ($logoCyanBmp) { $logoCyanBmp } else { $logoBmp }
    (Find-El 'LogoMag').Source  = if ($logoMagBmp)  { $logoMagBmp }  else { $logoBmp }
}

function Start-RingSpin([string]$rotName, [double]$from, [double]$to, [double]$seconds) {
    try {
        $anim = New-Object Windows.Media.Animation.DoubleAnimation($from, $to, [TimeSpan]::FromSeconds($seconds))
        $anim.RepeatBehavior = [Windows.Media.Animation.RepeatBehavior]::Forever
        # Endless, so it stops while nobody can see the window (Add-HeroSpin in the HERO block)
        Add-HeroSpin (Find-El $rotName) ([Windows.Media.RotateTransform]::AngleProperty) $anim
    } catch { }
}
Start-RingSpin 'AvOuterRot'    0   360  16
Start-RingSpin 'AvInnerRot'    360 0    11

$dot = [char]0x00B7
(Find-El 'ModeBadge').Text = $modeText
(Find-El 'GpuLabel').Text = $gpuText
(Find-El 'SourceLabel').Text = $sourceText
(Find-El 'DiskLabel').Text = "Disk $drive $freeGB GB free  $dot  User: $(Get-PlayingUser)"
(Find-El 'WowHintLabel').Text = $wowAddonHint
(Find-El 'PlayerNameBox').Text = $PlayerName
# The empty name box shows "Your name" until something is typed (no built-in or example name, owner 15 Dec).
$syncNameHint = { (Find-El 'PlayerNameHint').Visibility = if ((Find-El 'PlayerNameBox').Text) { 'Collapsed' } else { 'Visible' } }
(Find-El 'PlayerNameBox').Add_TextChanged($syncNameHint)
& $syncNameHint
(Find-El 'InstallDirBox').Text = $InstallDir

(Find-El 'DragBar').Add_MouseLeftButtonDown({ try { $window.DragMove() } catch { } })
(Find-El 'MinBtn').Add_Click({ $window.WindowState = 'Minimized' })
(Find-El 'CloseBtn').Add_Click({ $window.Close() })
(Find-El 'CancelBtn').Add_Click({ $window.Close() })
(Find-El 'AbortInstallBtn').Add_Click({ $window.Close() })
(Find-El 'DoneCloseBtn').Add_Click({ $window.Close() })
(Find-El 'FailCloseBtn').Add_Click({ $window.Close() })
# This window runs as administrator: pages, files and folders open as the signed-in user (common.ps1 Open-AsUser)
(Find-El 'TjxBadge').Add_MouseLeftButtonUp({ Open-AsUser $ProjectGitHub })
(Find-El 'FooterGh').Add_MouseLeftButtonUp({ Open-AsUser $ProjectGitHub })

function Update-DirTelemetry([string]$dirPath) {
    if (-not $dirPath -or -not $dirPath.Trim()) { return }
    $cleanDir = $dirPath.Trim().TrimEnd('\')
    $drv = try { [IO.Path]::GetPathRoot($cleanDir) } catch { $drive }
    $gb = try { [Math]::Floor((New-Object IO.DriveInfo $drv).AvailableFreeSpace / 1GB) } catch { 0 }
    $ex = Test-Path -LiteralPath (Join-Path $cleanDir 'server\kafka_server.py')
    (Find-El 'ModeBadge').Text = if ($ex) { 'UPGRADE READY' } else { 'FRESH INSTALL' }
    (Find-El 'DiskLabel').Text = "Disk $drv $gb GB free  $dot  User: $(Get-PlayingUser)"
}

(Find-El 'BrowseDirBtn').Add_Click({
    $dlg = New-Object System.Windows.Forms.FolderBrowserDialog
    $dlg.Description = 'Choose where to install True Kafka TTS'
    $dlg.ShowNewFolderButton = $true
    $cur = (Find-El 'InstallDirBox').Text.Trim()
    if ($cur -and (Test-Path -LiteralPath $cur)) {
        $dlg.SelectedPath = $cur
    } else {
        $parent = try { Split-Path $cur -Parent } catch { $env:ProgramFiles }
        if ($parent -and (Test-Path -LiteralPath $parent)) { $dlg.SelectedPath = $parent }
    }
    if ($dlg.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK -and $dlg.SelectedPath) {
        $picked = $dlg.SelectedPath.TrimEnd('\')
        if ((Split-Path $picked -Leaf) -ine 'KafkaTTS') { $picked = Join-Path $picked 'KafkaTTS' }
        (Find-El 'InstallDirBox').Text = $picked
        Update-DirTelemetry $picked
    }
    $dlg.Dispose()
})
(Find-El 'InstallDirBox').Add_LostFocus({ Update-DirTelemetry (Find-El 'InstallDirBox').Text })

(Find-El 'GuidePreviewBtn').Add_Click({
    # As the signed-in user, not in an administrator's browser (common.ps1)
    Open-AsUser (Join-Path $PSScriptRoot 'tutorial.html')
})
(Find-El 'HelperPreviewBtn').Add_Click({
    # Before installing, the Setup Guide shows the app (its pictures and what each tab does); the app itself
    # opens once it is installed.
    Open-AsUser (Join-Path $PSScriptRoot 'tutorial.html')
})

# ---- Live Motion Timer (multi-slice glitch on BY TJX logo) ----
$script:tickCount = 0
$logoCyanEl = Find-El 'LogoCyan'
$logoMagEl  = Find-El 'LogoMag'
$logoTearEl = Find-El 'LogoTear'

$timer = New-Object Windows.Threading.DispatcherTimer
$timer.Interval = [TimeSpan]::FromMilliseconds(65)
$timer.Add_Tick({
    $script:tickCount++
    $phase = $script:tickCount % 58
    if ($phase -eq 51) {
        $logoCyanEl.Clip = New-Object Windows.Media.RectangleGeometry (New-Object Windows.Rect(0, 4, 134, 20))
        $logoMagEl.Clip  = New-Object Windows.Media.RectangleGeometry (New-Object Windows.Rect(0, 26, 134, 22))
        $logoTearEl.Clip = New-Object Windows.Media.RectangleGeometry (New-Object Windows.Rect(0, 17, 134, 10))
        $logoCyanEl.Opacity = 0.92; (Find-El 'LogoCyanTx').X = -8; (Find-El 'LogoCyanSkew').AngleX = -5
        $logoMagEl.Opacity  = 0.92; (Find-El 'LogoMagTx').X  = 8;  (Find-El 'LogoMagSkew').AngleX  = 4
        $logoTearEl.Opacity = 0.85; (Find-El 'LogoTearTx').X = 10
        (Find-El 'LogoBaseTx').X = -2; (Find-El 'LogoBaseSkew').AngleX = -4
    } elseif ($phase -eq 52) {
        $logoCyanEl.Clip = New-Object Windows.Media.RectangleGeometry (New-Object Windows.Rect(0, 22, 134, 20))
        $logoMagEl.Clip  = New-Object Windows.Media.RectangleGeometry (New-Object Windows.Rect(0, 6, 134, 22))
        $logoCyanEl.Opacity = 0.88; (Find-El 'LogoCyanTx').X = 7;  (Find-El 'LogoCyanSkew').AngleX = 4
        $logoMagEl.Opacity  = 0.88; (Find-El 'LogoMagTx').X  = -7; (Find-El 'LogoMagSkew').AngleX  = -4
        $logoTearEl.Opacity = 0.75; (Find-El 'LogoTearTx').X = -9
        (Find-El 'LogoBaseTx').X = 3; (Find-El 'LogoBaseSkew').AngleX = 3
    } elseif ($phase -eq 53) {
        $logoCyanEl.Opacity = 0; $logoMagEl.Opacity = 0; $logoTearEl.Opacity = 0
        (Find-El 'LogoBaseTx').X = 0; (Find-El 'LogoBaseSkew').AngleX = 0
    }
})
# Runs only while the window can be seen (Suspend-Hero / Resume-Hero in the HERO block)
Add-HeroTimer $timer

# ---- Background install runner + multi-source live console (thread-safe in PS 5.1) ----
$script:proc = $null
$script:logFile = $null
$script:logOffset = [int64]0
$script:logPendingCr = $false
$script:curInstallLine = ''
$script:crLineActive = $false
$script:logLines = New-Object System.Collections.Generic.List[string]
$script:maxLogLines = 2200
$script:logDirty = $false
$script:sideLogs = @()
$script:currentStep = 0
$script:finalDir = $InstallDir
$script:finalVoice = $VoiceName
$script:installStarted = $false
$script:installSucceeded = $false
$script:ansiRx = [regex]'(\x1B\[[0-9;?]*[A-Za-z])'
$bc = New-Object Windows.Media.BrushConverter
function Brush([string]$h) { return $bc.ConvertFromString($h) }

function Set-ProgressBar([double]$pct, [string]$mode = 'running') {
    $clamped = [Math]::Max(0.0, [Math]::Min(100.0, $pct))
    $trackW = (Find-El 'ProgTrack').ActualWidth
    if ($trackW -lt 100) { $trackW = 612.0 }
    $fillW = [Math]::Max(10.0, ($trackW * $clamped / 100.0))
    $fillEl = Find-El 'ProgressFill'
    $fillEl.Width = $fillW
    $nodeX = [Math]::Max(0.0, [Math]::Min($trackW - 9.0, $fillW - 5.0))
    (Find-El 'ProgressNodeTx').X = $nodeX

    $glow = Find-El 'ProgressNodeGlow'
    $nodeEl = Find-El 'ProgressNode'
    if ($mode -eq 'done') {
        $fillEl.Background = Brush '#4FD8A0'
        $nodeEl.Background = Brush '#4FD8A0'
        $glow.Color = [Windows.Media.ColorConverter]::ConvertFromString('#4FD8A0')
    } elseif ($mode -eq 'failed') {
        $fillEl.Background = Brush '#FF6B81'
        $nodeEl.Background = Brush '#FF6B81'
        $glow.Color = [Windows.Media.ColorConverter]::ConvertFromString('#FF6B81')
    } else {
        $lg = New-Object Windows.Media.LinearGradientBrush
        $lg.StartPoint = New-Object Windows.Point(0, 0)
        $lg.EndPoint   = New-Object Windows.Point(1, 0)
        $lg.GradientStops.Add((New-Object Windows.Media.GradientStop([Windows.Media.ColorConverter]::ConvertFromString('#DB2F8C'), 0.0)))
        $lg.GradientStops.Add((New-Object Windows.Media.GradientStop([Windows.Media.ColorConverter]::ConvertFromString('#8B3FE8'), 0.55)))
        $lg.GradientStops.Add((New-Object Windows.Media.GradientStop([Windows.Media.ColorConverter]::ConvertFromString('#5EE1FF'), 1.0)))
        $fillEl.Background = $lg
        $nodeEl.Background = Brush '#FFFFFF'
        $glow.Color = [Windows.Media.ColorConverter]::ConvertFromString('#5EE1FF')
    }
    (Find-El 'StepPct').Text = "$([int][Math]::Round($clamped))%"
}

function Set-StepRail([int]$step, [string]$state = 'running') {
    for ($i = 1; $i -le 7; $i++) {
        $rule = Find-El "StepRule$i"
        $tick = Find-El "StepTick$i"
        $num  = Find-El "StepNum$i"
        $name = Find-El "StepName$i"
        if ($state -eq 'done' -or $i -lt $step) {
            $rule.Background = Brush '#4FD8A0'
            $tick.Visibility = 'Visible'
            $num.Visibility  = 'Collapsed'
            $name.Foreground = Brush '#D5DCEB'
        } elseif ($i -eq $step) {
            $tick.Visibility = 'Collapsed'
            $num.Visibility  = 'Visible'
            if ($state -eq 'failed') {
                $rule.Background = Brush '#FF6B81'
                $num.Foreground  = Brush '#FF6B81'
                $name.Foreground = Brush '#FF6B81'
            } else {
                $rule.Background = Brush '#EC5AA8'
                $num.Foreground  = Brush '#EC5AA8'
                $name.Foreground = Brush '#F5F7FC'
            }
        } else {
            $rule.Background = Brush '#2EFFFFFF'
            $tick.Visibility = 'Collapsed'
            $num.Visibility  = 'Visible'
            $num.Foreground  = Brush '#64718F'
            $name.Foreground = Brush '#64718F'
        }
    }
}

function Set-StepUi([int]$step, [string]$title, [double]$pctOverride = -1) {
    $script:currentStep = $step
    $pct = if ($pctOverride -ge 0) { $pctOverride } else { [Math]::Min(96, [int][Math]::Round($step * 100.0 / 7.0)) }
    (Find-El 'StepTitle').Text = "STEP 0$step OF 07  $dot  $title"
    (Find-El 'StepTitle').Foreground = Brush '#F5F7FC'
    (Find-El 'StatusTag').Text = 'INSTALLING'
    (Find-El 'StatusTag').Foreground = Brush '#EC5AA8'
    (Find-El 'StepPct').Foreground = Brush '#5EE1FF'
    Set-ProgressBar $pct 'running'
    Set-StepRail $step 'running'
}

function Add-ConsoleLine([string]$line, [bool]$isTagged = $false) {
    if ($isTagged -and $script:crLineActive -and $script:logLines.Count -gt 0) {
        $idx = $script:logLines.Count - 1
        $script:logLines.Insert($idx, $line)
    } else {
        if ($script:crLineActive -and $script:logLines.Count -gt 0) {
            $script:logLines[$script:logLines.Count - 1] = $line
            $script:crLineActive = $false
        } else {
            $script:logLines.Add($line)
        }
    }
    if ($script:logLines.Count -gt $script:maxLogLines) {
        $script:logLines.RemoveRange(0, $script:logLines.Count - $script:maxLogLines)
    }
    $script:logDirty = $true
}

function Update-CrLine([string]$line) {
    if ($script:crLineActive -and $script:logLines.Count -gt 0) {
        $script:logLines[$script:logLines.Count - 1] = $line
    } else {
        $script:logLines.Add($line)
        $script:crLineActive = $true
        if ($script:logLines.Count -gt $script:maxLogLines) {
            $script:logLines.RemoveRange(0, $script:logLines.Count - $script:maxLogLines)
        }
    }
    $script:logDirty = $true
}

function Flush-ConsoleBox {
    if (-not $script:logDirty) { return }
    $script:logDirty = $false
    $box = Find-El 'LogBox'
    $atBottom = ($box.ExtentHeight -le $box.ViewportHeight + 4) -or (($box.VerticalOffset + $box.ViewportHeight) -ge ($box.ExtentHeight - 28))
    $box.Text = [string]::Join("`r`n", $script:logLines)
    if ($atBottom) { $box.ScrollToEnd() }
}

function Init-CompanionLogs {
    $dirs = New-Object System.Collections.Generic.List[string]
    $d1 = Join-Path $env:LOCALAPPDATA 'KafkaTTS'
    [void]$dirs.Add($d1)
    try {
        $d2 = Get-LogDir
        if ($d2 -and (-not ($dirs | Where-Object { $_ -ieq $d2 }))) { [void]$dirs.Add($d2) }
    } catch { }
    $script:sideLogs = @()
    foreach ($dir in $dirs) {
        foreach ($entry in @(
            @{ Tag = 'server'; File = 'server.log' },
            @{ Tag = 'qwen';   File = 'qwen.log' },
            @{ Tag = 'bridge'; File = 'bridge.log' },
            @{ Tag = 'tray';   File = 'tray.log' }
        )) {
            $p = Join-Path $dir $entry.File
            $off = if (Test-Path -LiteralPath $p) { (Get-Item -LiteralPath $p).Length } else { [int64]0 }
            $script:sideLogs += [pscustomobject]@{ Tag = $entry.Tag; Path = $p; Offset = $off; Tail = '' }
        }
    }
}

function Read-CompanionLogs {
    foreach ($src in $script:sideLogs) {
        if (-not (Test-Path -LiteralPath $src.Path)) { continue }
        $fs = $null
        try {
            $fs = New-Object IO.FileStream($src.Path, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::ReadWrite)
            if ($fs.Length -lt $src.Offset) { $src.Offset = [int64]0; $src.Tail = '' }
            if ($fs.Length -le $src.Offset) { continue }
            [void]$fs.Seek($src.Offset, [IO.SeekOrigin]::Begin)
            $len = [int][Math]::Min(65536, $fs.Length - $src.Offset)
            $buf = New-Object byte[] $len
            $got = $fs.Read($buf, 0, $len)
            $src.Offset += $got
            if ($got -le 0) { continue }
            $chunk = $src.Tail + [Text.Encoding]::UTF8.GetString($buf, 0, $got)
            $parts = $chunk -split "`r?`n"
            if ($chunk -match "`n$") {
                $src.Tail = ''
            } else {
                $src.Tail = $parts[$parts.Length - 1]
                if ($parts.Length -gt 1) { $parts = $parts[0..($parts.Length - 2)] } else { $parts = @() }
            }
            foreach ($line in $parts) {
                $clean = $script:ansiRx.Replace($line, '').TrimEnd()
                if ($clean.Length -gt 0) {
                    Add-ConsoleLine "[$($src.Tag)] $clean" $true
                }
            }
        } catch { } finally {
            if ($fs) { $fs.Dispose() }
        }
    }
}

function Process-InstallChunk([string]$rawChunk) {
    $cleanChunk = $script:ansiRx.Replace($rawChunk, '')
    $len = $cleanChunk.Length
    $stepNames = @('', 'PRE-FLIGHT CHECK', 'RUST BRIDGE & SIGNING', 'PYTHON & PYTORCH', 'TTS SERVER TASK', '64-BIT SAPI VOICE', 'WOW VERIFY & TRAY', 'LIVE VOICE TEST')
    for ($i = 0; $i -lt $len; $i++) {
        $ch = $cleanChunk[$i]
        if ($script:logPendingCr) {
            $script:logPendingCr = $false
            if ($ch -eq "`n") {
                # Previous CR + this LF = normal CRLF line end
                $doneLine = $script:curInstallLine
                $script:curInstallLine = ''
                if ($doneLine -match '(?:STEP|PLAY)\s+0?(\d)/0?7') {
                    $n = [int]$Matches[1]
                    if ($n -ge 1 -and $n -le 7) { Set-StepUi $n $stepNames[$n] }
                }
                Add-ConsoleLine $doneLine $false
                continue
            } else {
                # Previous CR was a standalone carriage return (in-place progress update)
                if ($script:curInstallLine.Trim().Length -gt 0) {
                    Update-CrLine $script:curInstallLine
                }
                $script:curInstallLine = ''
            }
        }
        if ($ch -eq "`r") {
            $script:logPendingCr = $true
        } elseif ($ch -eq "`n") {
            $doneLine = $script:curInstallLine
            $script:curInstallLine = ''
            if ($doneLine -match '(?:STEP|PLAY)\s+0?(\d)/0?7') {
                $n = [int]$Matches[1]
                if ($n -ge 1 -and $n -le 7) { Set-StepUi $n $stepNames[$n] }
            }
            Add-ConsoleLine $doneLine $false
        } else {
            $script:curInstallLine += $ch
        }
    }
    # If an active partial progress line (e.g. pip download bar) sits in buffer, show it in place
    if ($script:curInstallLine.Trim().Length -gt 0) {
        Update-CrLine $script:curInstallLine
    }
}

function Read-InstallLog {
    if ($script:logFile -and (Test-Path -LiteralPath $script:logFile)) {
        $fs = $null
        try {
            $fs = New-Object IO.FileStream($script:logFile, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::ReadWrite)
            if ($fs.Length -gt $script:logOffset) {
                [void]$fs.Seek($script:logOffset, [IO.SeekOrigin]::Begin)
                $len = [int][Math]::Min(131072, $fs.Length - $script:logOffset)
                $buf = New-Object byte[] $len
                $got = $fs.Read($buf, 0, $len)
                $script:logOffset += $got
                if ($got -gt 0) {
                    $text = [Text.Encoding]::UTF8.GetString($buf, 0, $got)
                    Process-InstallChunk $text
                }
            }
        } catch { } finally {
            if ($fs) { $fs.Dispose() }
        }
    }
    Read-CompanionLogs
    Flush-ConsoleBox
}

function Show-InstallDone {
    $script:installSucceeded = $true
    Set-StepRail 7 'done'
    Set-ProgressBar 100 'done'
    (Find-El 'StepTitle').Text = 'INSTALLATION COMPLETE'
    (Find-El 'StepTitle').Foreground = Brush '#4FD8A0'
    (Find-El 'StatusTag').Text = 'COMPLETE'
    (Find-El 'StatusTag').Foreground = Brush '#4FD8A0'
    (Find-El 'StepPct').Foreground = Brush '#4FD8A0'
    (Find-El 'StepSub').Text = "Restart WoW, type /sp, and pick '$($script:finalVoice)'. Open True Kafka TTS anytime from the tray."
    (Find-El 'RunningDock').Visibility = 'Collapsed'
    (Find-El 'FailedDock').Visibility  = 'Collapsed'
    (Find-El 'DoneDock').Visibility    = 'Visible'
}

function Show-InstallFailed([int]$exitCode, [int]$failedStep) {
    $stepNum = if ($failedStep -ge 1 -and $failedStep -le 7) { $failedStep } else { 1 }
    $pct = [Math]::Max(8, [int][Math]::Round($stepNum * 100.0 / 7.0))
    Set-StepRail $stepNum 'failed'
    Set-ProgressBar $pct 'failed'
    (Find-El 'StepTitle').Text = "INSTALL STOPPED (EXIT CODE $exitCode)"
    (Find-El 'StepTitle').Foreground = Brush '#FF6B81'
    (Find-El 'StatusTag').Text = 'FAILED'
    (Find-El 'StatusTag').Foreground = Brush '#FF6B81'
    (Find-El 'StepPct').Foreground = Brush '#FF6B81'
    (Find-El 'StepSub').Text = 'Review the error below, copy or open the log if needed, then click Try again.'
    (Find-El 'RunningDock').Visibility = 'Collapsed'
    (Find-El 'DoneDock').Visibility    = 'Collapsed'
    (Find-El 'FailedDock').Visibility  = 'Visible'
}

function Copy-ConsoleToClipboard {
    try {
        $txt = (Find-El 'LogBox').Text
        if ($txt) {
            [Windows.Clipboard]::SetText($txt)
            (Find-El 'LogMetaLabel').Text = 'Copied console log to clipboard'
        }
    } catch { }
}

function Open-LiveLogFile {
    try {
        if ($script:logFile -and (Test-Path -LiteralPath $script:logFile)) {
            Open-AsUser $script:logFile
        } else {
            Open-AsUser (Join-Path $env:LOCALAPPDATA 'KafkaTTS')
        }
    } catch { }
}

(Find-El 'CopyLogBtn').Add_Click({ Copy-ConsoleToClipboard })
(Find-El 'FailCopyLogBtn').Add_Click({ Copy-ConsoleToClipboard })
(Find-El 'OpenLogBtn').Add_Click({ Open-LiveLogFile })
(Find-El 'FailOpenLogsBtn').Add_Click({
    $dir = Join-Path $env:LOCALAPPDATA 'KafkaTTS'
    if (Test-SafeUserPath $dir) { New-Item -ItemType Directory -Force -Path $dir | Out-Null }
    Open-AsUser $dir
})
(Find-El 'RetryInstallBtn').Add_Click({
    (Find-El 'ProgressPanel').Visibility = 'Collapsed'
    (Find-El 'SetupPanel').Visibility = 'Visible'
})

$pollTimer = New-Object Windows.Threading.DispatcherTimer
$pollTimer.Interval = [TimeSpan]::FromMilliseconds(150)
$pollTimer.Add_Tick({
    Read-InstallLog
    if ($script:proc -and $script:proc.HasExited) {
        $pollTimer.Stop()
        Read-InstallLog
        if ($script:curInstallLine.Trim().Length -gt 0) {
            Add-ConsoleLine $script:curInstallLine $false
            $script:curInstallLine = ''
            $script:logPendingCr = $false
            Flush-ConsoleBox
        }
        $code = $script:proc.ExitCode
        if ($code -eq 0) {
            Show-InstallDone
        } else {
            Show-InstallFailed $code $script:currentStep
        }
    }
})

(Find-El 'InstallBtn').Add_Click({
    if ($PreviewOnly) {
        [Windows.MessageBox]::Show('Running in -PreviewOnly mode (no Admin changes). Launch Install Kafka.cmd as Administrator to install.', 'True Kafka TTS by TJX') | Out-Null
        return
    }
    $script:finalDir = (Find-El 'InstallDirBox').Text.Trim()
    $chosenName = Get-CleanPlayerName (Find-El 'PlayerNameBox').Text
    if (-not $script:finalDir) { $script:finalDir = Join-Path $env:ProgramFiles 'KafkaTTS' }
    # A folder install.ps1 would refuse (a link, another account's, one with other things in it): said now
    $folderProblem = Get-InstallFolderProblem $script:finalDir
    if ($folderProblem) {
        [Windows.MessageBox]::Show("$($script:finalDir) $folderProblem.", 'True Kafka TTS by TJX') | Out-Null
        return
    }
    $script:finalVoice = $VoiceName
    $script:installStarted = $true
    $script:installSucceeded = $false

    (Find-El 'SetupPanel').Visibility = 'Collapsed'
    (Find-El 'ProgressPanel').Visibility = 'Visible'
    (Find-El 'RunningDock').Visibility = 'Visible'
    (Find-El 'DoneDock').Visibility = 'Collapsed'
    (Find-El 'FailedDock').Visibility = 'Collapsed'
    (Find-El 'LogMetaLabel').Text = 'install, server, qwen, bridge and app logs'

    $script:logLines.Clear()
    $script:curInstallLine = ''
    $script:logPendingCr = $false
    $script:crLineActive = $false
    $script:logDirty = $true
    Flush-ConsoleBox
    Set-StepUi 1 'PRE-FLIGHT CHECK'

    $logRoot = Join-Path $env:LOCALAPPDATA 'KafkaTTS'
    $script:logFile = Join-Path $logRoot 'install-live.log'
    $script:logOffset = [int64]0
    # This window runs as administrator, and the folder is the player's: never written through a link (common.ps1)
    if (-not (Write-UserFile $script:logFile '')) {
        [Windows.MessageBox]::Show("$logRoot is a link to another folder. Remove the link (or the folder) and run Install Kafka again.", 'True Kafka TTS by TJX') | Out-Null
        return
    }
    Init-CompanionLogs

    $instScript = Join-Path $PSScriptRoot 'install.ps1'
    $switches = @('-Yes')
    if (-not (Find-El 'ChkTasks').IsChecked) { $switches += '-NoTask' }
    if ($FastUpdate -and (Test-Path -LiteralPath (Join-Path $script:finalDir 'venv\.kafka-ok')) -and (Test-Path -LiteralPath (Join-Path $script:finalDir 'venv\Scripts\python.exe'))) { $switches += '-SkipPython' }
    $psExe = Join-Path $PSHOME 'powershell.exe'

    # The name and the folder reach cmd only as environment variables (common.ps1 New-InstallerStartInfo): a name
    # such as  x" & calc & "  is text, never a command run as administrator.
    $psi = New-InstallerStartInfo -PsExe $psExe -Script $instScript -InstallDir $script:finalDir -VoiceName $script:finalVoice `
        -PlayerName $chosenName -Switches $switches -LogFile $script:logFile
    $psi.WorkingDirectory = $PSScriptRoot

    $p = New-Object System.Diagnostics.Process
    $p.StartInfo = $psi
    [void]$p.Start()
    $script:proc = $p
    $pollTimer.Start()
})

(Find-El 'DoneGuideBtn').Add_Click({
    $g = Join-Path $script:finalDir 'tutorial.html'
    if (-not (Test-Path -LiteralPath $g)) { $g = Join-Path $PSScriptRoot 'tutorial.html' }
    Open-AsUser $g
})
(Find-El 'DoneHelperBtn').Add_Click({
    # The installed True Kafka TTS.exe, opened as the signed-in user (this window runs as administrator): common.ps1
    Start-VoiceStudio $script:finalDir
})
(Find-El 'DoneTestBtn').Add_Click({
    $cmd = Join-Path $script:finalDir 'Test Kafka Voice.cmd'
    if (Test-Path -LiteralPath $cmd) { Start-Process -FilePath 'cmd.exe' -ArgumentList '/d', '/c', "`"$cmd`"" -WorkingDirectory $script:finalDir }
})
(Find-El 'DoneSimBtn').Add_Click({
    $sim = Join-Path $script:finalDir 'simulate-wow.ps1'
    if (Test-Path -LiteralPath $sim) {
        Start-Process -FilePath (Join-Path $PSHOME 'powershell.exe') -ArgumentList '-NoExit', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$sim`""
    }
})

$window.Add_Closing({
    param($sender, $e)
    if ($script:proc -and (-not $script:proc.HasExited) -and (-not $env:KAFKA_UI_SHOT)) {
        $ans = [Windows.MessageBox]::Show(
            "True Kafka TTS is still installing. Closing now will leave setup unfinished.`n`nStop the install and close this window?",
            'Install in progress',
            [Windows.MessageBoxButton]::YesNo,
            [Windows.MessageBoxImage]::Warning
        )
        if ($ans -ne [Windows.MessageBoxResult]::Yes) {
            $e.Cancel = $true
            return
        }
        try {
            & (Join-Path $env:SystemRoot 'System32\taskkill.exe') /PID $script:proc.Id /T /F 2>&1 | Out-Null
        } catch {
            try { $script:proc.Kill() } catch { }
        }
    }
})

$window.Add_Closed({
    $timer.Stop()
    $pollTimer.Stop()
})

# ---- Preview panel state (used by install/tests/ui_checks.ps1 via KAFKA_UI_PANEL=progress|done|failed) ----
function Apply-PreviewPanel([string]$panelName) {
    if (-not $panelName) { return }
    (Find-El 'SetupPanel').Visibility = 'Collapsed'
    (Find-El 'ProgressPanel').Visibility = 'Visible'
    $script:logLines.Clear()
    $script:crLineActive = $false
    if ($panelName -eq 'progress') {
        Set-StepUi 3 'PYTHON & PYTORCH' 46
        (Find-El 'RunningDock').Visibility = 'Visible'
        (Find-El 'DoneDock').Visibility    = 'Collapsed'
        (Find-El 'FailedDock').Visibility  = 'Collapsed'
        @(
            '  STEP 01/07 | Pre-flight checks passed (RTX 3070 Ti, 8 GB VRAM, 262 GB free)'
            '  STEP 02/07 | Signed kafka_sapi.dll + 6 helper scripts with per-PC RSA-3072 cert'
            '  STEP 03/07 | Setting up Python 3.12 virtual environment in C:\Program Files\KafkaTTS\venv'
            '  Installing faster-qwen3-tts, qwen-tts-hf, piper-tts, pystray, pillow...'
            '  Downloading torch-2.9.1+cu128-cp312-win_amd64.whl  [################--------] 68%  1.8/2.6 GB'
            '[server] supervisor listening on 127.0.0.1:41729 (piper backup ready)'
            '[qwen]   loading Qwen3-TTS-12Hz-1.7B-Base onto cuda:0...'
        ) | ForEach-Object { Add-ConsoleLine $_ $false }
        Flush-ConsoleBox
    } elseif ($panelName -eq 'done') {
        @(
            '  STEP 01/07 | Pre-flight checks passed (RTX 3070 Ti, 8 GB VRAM)'
            '  STEP 02/07 | Signed kafka_sapi.dll and trusted per-PC code-signing cert'
            '  STEP 03/07 | Python 3.12 venv + PyTorch 2.9.1 cu128 + faster-qwen3-tts ready'
            '  STEP 04/07 | Registered the TTS server task "KafkaTTS Server"'
            '  STEP 05/07 | Registered 64-bit SAPI voice "Spoken Players Kafka"'
            '[server] Qwen3-TTS 1.7B warm on cuda:0 (2.1x realtime)'
            '[qwen]   CUDA graph capture complete (24 kHz streaming ready)'
            '[tray]   Kafka tray icon active (green ring, quiet mode)'
            '[bridge] Spoken Players Kafka test line delivered via 127.0.0.1:41729 (qwen)'
            '  STEP 07/07 | Live voice test passed: True Kafka spoke cleanly.'
        ) | ForEach-Object { Add-ConsoleLine $_ $false }
        Flush-ConsoleBox
        Show-InstallDone
    } elseif ($panelName -eq 'failed') {
        @(
            '  STEP 01/07 | Pre-flight checks passed (262 GB free on C:\)'
            '  STEP 02/07 | Signed kafka_sapi.dll and trusted per-PC code-signing cert'
            '  STEP 03/07 | Installing PyTorch 2.9.1+cu128 from local wheels...'
            '  ERROR: Could not unpack torch wheel - C:\Program Files\KafkaTTS\venv\Lib\site-packages is locked.'
            '[server] stopped (install aborted at step 3)'
            '  Close any running Python or WoW window using KafkaTTS, then click Try again.'
        ) | ForEach-Object { Add-ConsoleLine $_ $false }
        Flush-ConsoleBox
        Show-InstallFailed 1 3
    }
}

if ($env:KAFKA_UI_PANEL) {
    Apply-PreviewPanel $env:KAFKA_UI_PANEL
}

# ---- Dev / CI screenshot hook (install/tests/ui_checks.ps1): KAFKA_UI_SHOT=<file.png> renders this window once, then closes ----
if ($env:KAFKA_UI_SHOT) {
    $window.Add_ContentRendered({
        $shotTimer = New-Object Windows.Threading.DispatcherTimer
        $shotTimer.Interval = [TimeSpan]::FromMilliseconds(1600)
        $shotTimer.Add_Tick({
            param($sender, $tickArgs)
            $sender.Stop()
            try {
                if ($env:KAFKA_UI_PANEL) { Apply-PreviewPanel $env:KAFKA_UI_PANEL }
                # The designed size comes from the XAML: a screen smaller than the window (a CI runner) clamps the real one
                $shotW = [int][Math]::Ceiling($window.ActualWidth)
                $shotH = [int][Math]::Ceiling($window.ActualHeight)
                if ($xamlRaw -match '<Window[^>]*?\sWidth="(\d+)"\s+Height="(\d+)"') { $shotW = [int]$Matches[1]; $shotH = [int]$Matches[2] }
                $shotRoot = $window.Content
                if ($window.ActualWidth -lt $shotW -or $window.ActualHeight -lt $shotH) {
                    $shotRoot.Measure((New-Object Windows.Size($shotW, $shotH)))
                    $shotRoot.Arrange((New-Object Windows.Rect(0, 0, $shotW, $shotH)))
                    $shotRoot.UpdateLayout()
                }
                $rtb = New-Object Windows.Media.Imaging.RenderTargetBitmap($shotW, $shotH, 96, 96, [Windows.Media.PixelFormats]::Pbgra32)
                $rtb.Render($shotRoot)
                $enc = New-Object Windows.Media.Imaging.PngBitmapEncoder
                $enc.Frames.Add([Windows.Media.Imaging.BitmapFrame]::Create($rtb))
                $shotStream = [IO.File]::Create($env:KAFKA_UI_SHOT)
                try { $enc.Save($shotStream) } finally { $shotStream.Dispose() }
            } catch {
                [IO.File]::WriteAllText("$($env:KAFKA_UI_SHOT).err", "$_")
            }
            $window.Close()
        })
        $shotTimer.Start()
    })
}

[void]$window.ShowDialog()
if (-not $PreviewOnly -and -not $script:installSucceeded) {
    if (-not $script:installStarted) {
        try { [void](Write-UserFile (Join-Path (Join-Path $env:LOCALAPPDATA 'KafkaTTS') 'installer-status.txt') 'cancelled') } catch { }
    }
    exit 1
}

} catch {
    Write-FatalInstallerError "$($_.Exception.Message)`n$($_.ScriptStackTrace)"
    exit 1
}
