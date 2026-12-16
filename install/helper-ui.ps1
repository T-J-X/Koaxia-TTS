<#
.SYNOPSIS
  Koaxia TTS by TJX - Live Voice Studio Helper (Windows 11 Full-Bleed Glass WPF).
  Full 16:9 cinematic backdrop showing Kafka uncropped on the open right stage with
  animated glowing Electric Blue & Neon Purple orbital rings (shifting to Amber for
  Piper CPU backup and Crimson Red when offline), true multi-slice chromatic VHS
  glitching on the BY TJX chrome logo, liquid-glass capsule buttons, airy frosted-glass
  Voice Studio chatbox (Enter to speak, Up/Down history, Esc to stop), one-click /sp
  WoW setup, and live 6-point Windows SAPI 5 + Authenticode trust diagnostics.
#>
[CmdletBinding()]
param(
    [int]$Port = 41729,
    [string]$VoiceName = '',
    [string]$PlayerName = '',
    [ValidateSet('auto', 'green', 'amber', 'red')]
    [string]$PreviewState = 'auto',
    # Previews and CI shots: hold Kafka's threads at this voice level (0 at rest .. 1 loud) as if she were speaking
    [ValidateRange(-1.0, 1.0)]
    [double]$PreviewVoice = -1,
    # At logon (the KafkaTTS Tray task): start hidden in the tray, the window opens from the tray icon
    [switch]$StartMinimized
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'common.ps1')

# One app: Koaxia TTS is this window and its tray icon, once. Started again (the Start menu, the installer), it
# only asks the running one to show its window (the show event: a window hidden in the tray has no handle to focus).
$mutex = $null
if (-not $env:KAFKA_UI_SHOT) {
    $createdNew = $false
    $mutex = New-Object System.Threading.Mutex($true, $AppMutexName, [ref]$createdNew)
    if (-not $createdNew) {
        $show = $null
        try {
            if ([Threading.EventWaitHandle]::TryOpenExisting($AppShowEventName, [ref]$show)) {
                if (-not $StartMinimized) { [void]$show.Set() }
                $show.Dispose()
                return
            }
        } catch { }
        # An app from before the show event: bring its window to the front
        try {
            Add-Type -Namespace KafkaWin -Name Focus -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
[DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
'@ -ErrorAction SilentlyContinue
            Get-Process -Name powershell -ErrorAction SilentlyContinue | Where-Object {
                $_.MainWindowTitle -like 'Koaxia TTS*' -and $_.MainWindowHandle -ne [IntPtr]::Zero
            } | Select-Object -First 1 | ForEach-Object {
                [KafkaWin.Focus]::ShowWindow($_.MainWindowHandle, 9) | Out-Null
                [KafkaWin.Focus]::SetForegroundWindow($_.MainWindowHandle) | Out-Null
            }
        } catch { }
        return
    }
}

Add-Type -AssemblyName PresentationFramework, PresentationCore, WindowsBase

# Give this window its own Windows Taskbar AppUserModelID so it displays Kafka's real icon instead of PowerShell
try {
    Add-Type -Namespace KafkaShell -Name AppId -MemberDefinition @'
[DllImport("shell32.dll", CharSet = CharSet.Unicode)]
public static extern int SetCurrentProcessExplicitAppUserModelID(string AppID);
'@ -ErrorAction SilentlyContinue
    [KafkaShell.AppId]::SetCurrentProcessExplicitAppUserModelID('TJX.TrueKafkaTTS.VoiceStudio') | Out-Null
} catch { }

# Resolve install folder (works both from C:\Program Files\Koaxia TTS and from a repo checkout)
$Here = $PSScriptRoot
# Program Files\Koaxia TTS, or Program Files\KafkaTTS of earlier kits
$InstalledRoot = Join-Path $env:ProgramFiles 'Koaxia TTS'
if (-not (Test-Path -LiteralPath (Join-Path $InstalledRoot 'server\kafka_server.py')) -and
    (Test-Path -LiteralPath (Join-Path $env:ProgramFiles 'KafkaTTS\server\kafka_server.py'))) { $InstalledRoot = Join-Path $env:ProgramFiles 'KafkaTTS' }
$AppRoot = if (Test-Path -LiteralPath (Join-Path $Here 'server\kafka_server.py')) {
    $Here
} elseif (Test-Path -LiteralPath (Join-Path $InstalledRoot 'server\kafka_server.py')) {
    $InstalledRoot
} else {
    $Here
}

$Assets = Join-Path $Here 'assets'
if (-not (Test-Path -LiteralPath $Assets)) { $Assets = Join-Path $AppRoot 'assets' }
$FontsDir = Join-Path $Assets 'fonts'
$FontUri = if (Test-Path -LiteralPath $FontsDir) { (New-Object Uri(($FontsDir.TrimEnd('\') + '\'))).AbsoluteUri } else { '' }
$DisplayFontSpec = if ($FontUri) { "$FontUri#Exo 2, Exo 2, Segoe UI Variable Display, Segoe UI" } else { 'Exo 2, Segoe UI Variable Display, Segoe UI' }
$MonoFontSpec    = if ($FontUri) { "$FontUri#JetBrains Mono, JetBrains Mono, Cascadia Code, Consolas" } else { 'JetBrains Mono, Cascadia Code, Consolas' }
$LogDir = Join-Path $env:LOCALAPPDATA 'KafkaTTS'

# Read saved settings from registry (HKCU overrides HKLM so PlayerName saves without UAC)
$savedPort = Get-RegValue $SettingsKey 'Port'
if ($savedPort -and -not $PSBoundParameters.ContainsKey('Port')) {
    $pVal = 0; if ([int]::TryParse("$savedPort", [ref]$pVal) -and $pVal -gt 0) { $Port = $pVal }
}
$UserSettingsKey = 'HKCU:\SOFTWARE\KafkaTTS'
$savedName = Get-RegValue $UserSettingsKey 'PlayerName'
if (-not $savedName -or -not "$savedName".Trim()) { $savedName = Get-RegValue $SettingsKey 'PlayerName' }
if (-not $PlayerName) { $PlayerName = if ($savedName -and "$savedName".Trim()) { "$savedName".Trim() } else { '' } }
$script:playerName = $PlayerName
$savedToken = Get-RegValue $SettingsKey 'TokenKey'
$TokenKey = if ($savedToken) { "$savedToken" } else { 'SpokenPlayers_kafka' }
if (-not $VoiceName) {
    $vVal = Get-RegValue (Join-Path $VoicesTokens $TokenKey) ''
    $VoiceName = if ($vVal) { "$vVal" } else { 'Spoken Players Kafka' }
}

$xamlRaw = @'
<Window xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"
        xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml"
        Title="Koaxia TTS by TJX"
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

    <!-- Theme brushes: the kit's dark glass values under the names the column's text, cards and controls read
         (with DynamicResource), so code can point an element at a state colour by name. -->
    <SolidColorBrush x:Key="ThemeInkHi" Color="#F5F7FC"/>
    <SolidColorBrush x:Key="ThemeInk" Color="#D5DCEB"/>
    <SolidColorBrush x:Key="ThemeInkMuted" Color="#93A0BC"/>
    <SolidColorBrush x:Key="ThemeInkFaint" Color="#64718F"/>
    <SolidColorBrush x:Key="ThemeBrand" Color="#EC5AA8"/>
    <SolidColorBrush x:Key="ThemeAccent" Color="#5EE1FF"/>
    <SolidColorBrush x:Key="ThemeOk" Color="#4FD8A0"/>
    <SolidColorBrush x:Key="ThemeWarn" Color="#F5B544"/>
    <SolidColorBrush x:Key="ThemeBad" Color="#FF6B81"/>
    <LinearGradientBrush x:Key="ThemeGlass" StartPoint="0,0" EndPoint="0,1">
      <GradientStop Color="#8F151D35" Offset="0"/>
      <GradientStop Color="#8F0D1427" Offset="1"/>
    </LinearGradientBrush>
    <LinearGradientBrush x:Key="ThemeGlassRaised" StartPoint="0,0" EndPoint="0,1">
      <GradientStop Color="#A8222C4A" Offset="0"/>
      <GradientStop Color="#A8141C33" Offset="1"/>
    </LinearGradientBrush>
    <SolidColorBrush x:Key="ThemeWell" Color="#B8070B16"/>
    <SolidColorBrush x:Key="ThemeChip" Color="#70101729"/>
    <SolidColorBrush x:Key="ThemeHairline" Color="#2EFFFFFF"/>
    <LinearGradientBrush x:Key="ThemeEdge" StartPoint="0,0" EndPoint="0,1">
      <GradientStop Color="#5CFFFFFF" Offset="0"/>
      <GradientStop Color="#1FFFFFFF" Offset="0.4"/>
      <GradientStop Color="#14FFFFFF" Offset="1"/>
    </LinearGradientBrush>

    <!-- Tab of the segmented bar. The kit has no tab, so this one is built the kit's way: hover is a veil of the
         tab's own text colour, press sinks 3%, Tab shows the kit focus ring. Select-HelperTab gives the open tab
         its raised pill (Background and BorderBrush) and its brighter text. -->
    <Style x:Key="SegTabBtn" TargetType="Button">
      <Setter Property="Height" Value="28"/>
      <Setter Property="Padding" Value="14,0"/>
      <Setter Property="Foreground" Value="#93A0BC"/>
      <Setter Property="Background" Value="Transparent"/>
      <Setter Property="BorderBrush" Value="Transparent"/>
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
            </ControlTemplate.Triggers>
          </ControlTemplate>
        </Setter.Value>
      </Setter>
    </Style>

    <!-- The composer's text box. It has no border or fill of its own (the ComposerShell capsule around it is the
         field) and shows a hint while it is empty; the hint text comes from Tag. The kit's KInput is a boxed field. -->
    <Style x:Key="ComposerInput" TargetType="TextBox">
      <Setter Property="Height" Value="36"/>
      <Setter Property="Padding" Value="0"/>
      <Setter Property="Background" Value="Transparent"/>
      <Setter Property="Foreground" Value="#F5F7FC"/>
      <Setter Property="BorderThickness" Value="0"/>
      <Setter Property="CaretBrush" Value="#5EE1FF"/>
      <Setter Property="SelectionBrush" Value="#885EE1FF"/>
      <Setter Property="FontSize" Value="12"/>
      <Setter Property="VerticalContentAlignment" Value="Center"/>
      <Setter Property="SnapsToDevicePixels" Value="True"/>
      <Setter Property="FocusVisualStyle" Value="{x:Null}"/>
      <Setter Property="Template">
        <Setter.Value>
          <ControlTemplate TargetType="TextBox">
            <Grid Background="Transparent">
              <!-- 2px in from the left: typed text starts 2px inside the text box, and the hint must sit under it -->
              <TextBlock x:Name="hint" Text="{TemplateBinding Tag}" Foreground="{DynamicResource ThemeInkMuted}"
                         FontSize="{TemplateBinding FontSize}" Margin="2,0,0,0" VerticalAlignment="Center"
                         TextTrimming="CharacterEllipsis" IsHitTestVisible="False" Visibility="Collapsed"/>
              <ScrollViewer x:Name="PART_ContentHost" VerticalAlignment="Center" Margin="0"
                            HorizontalScrollBarVisibility="Hidden" VerticalScrollBarVisibility="Hidden"/>
            </Grid>
            <ControlTemplate.Triggers>
              <Trigger Property="Text" Value="">
                <Setter TargetName="hint" Property="Visibility" Value="Visible"/>
              </Trigger>
            </ControlTemplate.Triggers>
          </ControlTemplate>
        </Setter.Value>
      </Setter>
    </Style>
  </Window.Resources>

  <!-- Outer Full-Bleed 16:9 Cinematic Storm Glass Shell (1200x676 inner matches 1344x756 kafka_hero.png 1:1) -->
  <Border CornerRadius="20" Background="#0C111D" BorderBrush="#483EE6FF" BorderThickness="1.1" Margin="12">
    <Border.Effect>
      <DropShadowEffect Color="#000000" BlurRadius="28" ShadowDepth="6" Direction="270" Opacity="0.78"/>
    </Border.Effect>

    <Border CornerRadius="19" ClipToBounds="True">
      <Grid>
        <!-- ====================================================================== -->
        <!-- LAYER 0: FULL-BLEED BESPOKE KAFKA STUDIO HERO + LEFT FROSTED BLUR LENS -->
        <!-- ====================================================================== -->
        <!-- Kafka in 3D: backdrop, threads behind her, Kafka, threads in front (built by the HERO block below) -->
        <Grid x:Name="HeroStage" IsHitTestVisible="False" ClipToBounds="True"/>

        <!-- Real GPU Backdrop Blur Lens behind the left UI studio (Kafka on right stays 100% razor-sharp!) -->
        <Border HorizontalAlignment="Left" Width="676" Margin="12,12,0,12" CornerRadius="18" ClipToBounds="True" Opacity="0.78" IsHitTestVisible="False">
          <!-- A live, blurred copy of the stage under the glass (the HERO block fills it); it reaches 30 px past
               the glass on every side so the blur has no dark rim -->
          <Rectangle x:Name="HeroLens" Margin="-30">
            <Rectangle.Effect><BlurEffect Radius="26" RenderingBias="Performance"/></Rectangle.Effect>
          </Rectangle>
        </Border>

        <!-- Tinted Indigo-Violet Liquid Glass Scrim on left, 100% transparent over Kafka on right -->
        <Rectangle x:Name="LeftScrim" IsHitTestVisible="False">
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
        <Rectangle x:Name="EdgeShade" IsHitTestVisible="False">
          <Rectangle.Fill>
            <LinearGradientBrush StartPoint="0.5,0" EndPoint="0.5,1">
              <GradientStop Color="#550A0E19" Offset="0.00"/>
              <GradientStop Color="#000A0E19" Offset="0.16"/>
              <GradientStop Color="#000A0E19" Offset="0.82"/>
              <GradientStop Color="#660A0E19" Offset="1.00"/>
            </LinearGradientBrush>
          </Rectangle.Fill>
        </Rectangle>
        <!-- Fine grain exactly over the blurred lens (same place, size and corners); the script fills it -->
        <Rectangle x:Name="LensGrain" HorizontalAlignment="Left" Width="676" Margin="12,12,0,12" RadiusX="18" RadiusY="18"
                   IsHitTestVisible="False" Opacity="0.05"/>

        <!-- ====================================================================== -->
        <!-- LAYER 2: TOP BAR (drag the window here; caption left, window buttons right) -->
        <!-- ====================================================================== -->
        <Border x:Name="DragBar" VerticalAlignment="Top" Height="44" Background="Transparent" Padding="24,10,16,0">
          <Grid>
            <TextBlock x:Name="StudioVersionLabel" Text="VOICE STUDIO" Style="{StaticResource KTextLabel}" Foreground="{DynamicResource ThemeInkMuted}" VerticalAlignment="Center"/>

            <!-- These sit over Kafka's art, not over the glass column -->
            <StackPanel Orientation="Horizontal" HorizontalAlignment="Right" VerticalAlignment="Center">
              <Button x:Name="UpdateCheckBtn" Style="{StaticResource KBtnIcon}" ToolTip="Check GitHub for updates" Margin="0,0,6,0">
                <Grid Width="16" Height="16">
                  <Path Width="12" Height="12" Stretch="Uniform" Fill="{Binding Foreground, RelativeSource={RelativeSource AncestorType=Button}}"
                        Data="M11,2 L13,2 L13,9.5 L15.5,7 L17,8.5 L12,13.5 L7,8.5 L8.5,7 L11,9.5 Z M5,15 H19 V17 H5 Z"/>
                  <Ellipse x:Name="UpdateBtnDot" Width="5" Height="5" Fill="{DynamicResource ThemeOk}" HorizontalAlignment="Right" VerticalAlignment="Top" Margin="0,-1,-1,0" Visibility="Collapsed"/>
                </Grid>
              </Button>
              <Button x:Name="RefreshBtn" Style="{StaticResource KBtnIcon}" ToolTip="Refresh live status (F5)" Margin="0,0,6,0">
                <Path Width="12" Height="12" Stretch="Uniform" Fill="{Binding Foreground, RelativeSource={RelativeSource AncestorType=Button}}"
                      Data="M17.65,6.35A7.958,7.958 0 0,0 12,4A8,8 0 0,0 4,12A8,8 0 0,0 12,20C15.73,20 18.84,17.45 19.73,14H17.65C16.83,16.33 14.61,18 12,18A6,6 0 0,1 6,12A6,6 0 0,1 12,6C13.66,6 15.14,6.69 16.22,7.78L13,11H20V4L17.65,6.35Z"/>
              </Button>
              <Button x:Name="MinBtn" Style="{StaticResource KBtnIcon}" ToolTip="Minimize" Margin="0,0,6,0">
                <Path Width="10" Height="2" Stretch="Uniform" Fill="{Binding Foreground, RelativeSource={RelativeSource AncestorType=Button}}" Data="M0,0 H10 V1.5 H0 Z"/>
              </Button>
              <Button x:Name="CloseBtn" Style="{StaticResource KBtnIconClose}" ToolTip="Close (Alt+F4)">
                <Path Width="10" Height="10" Stretch="Uniform" Stroke="{Binding Foreground, RelativeSource={RelativeSource AncestorType=Button}}" StrokeThickness="1.7" Data="M1,1 L9,9 M9,1 L1,9"/>
              </Button>
            </StackPanel>
          </Grid>
        </Border>

        <!-- ====================================================================== -->
        <!-- LAYER 3: THE LEFT GLASS COLUMN (648px: title, tabs, update banner, tab, footer) -->
        <!-- ====================================================================== -->
        <Grid HorizontalAlignment="Left" Width="648" Margin="24,44,0,16">
          <Grid.RowDefinitions>
            <RowDefinition Height="Auto"/>
            <RowDefinition Height="Auto"/>
            <RowDefinition Height="Auto"/>
            <RowDefinition Height="*"/>
            <RowDefinition Height="Auto"/>
          </Grid.RowDefinitions>

          <!-- ROW 0: Kafka's portrait in its state rings, the title and the live status -->
          <Grid Grid.Row="0" Margin="0,4,0,16">
            <Grid.ColumnDefinitions>
              <ColumnDefinition Width="Auto"/>
              <ColumnDefinition Width="*"/>
            </Grid.ColumnDefinitions>

            <!-- 104x104 Kafka Portrait inside Animated Dual Electric Blue & Neon Purple Glowing Rings -->
            <Grid Grid.Column="0" Width="104" Height="104" Margin="0,0,16,0" VerticalAlignment="Center">
              <!-- Outer glowing Electric Blue -> Neon Purple ring -->
              <Ellipse x:Name="AvRingOuter" Width="102" Height="102" StrokeThickness="2.8" StrokeDashArray="18 5 4 5" RenderTransformOrigin="0.5,0.5">
                <Ellipse.Stroke>
                  <LinearGradientBrush StartPoint="0,0" EndPoint="1,1">
                    <GradientStop Color="#3EE6FF" Offset="0"/>
                    <GradientStop Color="#5B7CFF" Offset="0.42"/>
                    <GradientStop Color="#A855F7" Offset="0.78"/>
                    <GradientStop Color="#E03B9D" Offset="1"/>
                  </LinearGradientBrush>
                </Ellipse.Stroke>
                <Ellipse.Effect>
                  <DropShadowEffect x:Name="AvatarGlow" Color="#3EE6FF" BlurRadius="20" ShadowDepth="0" Opacity="0.88"/>
                </Ellipse.Effect>
                <Ellipse.RenderTransform>
                  <RotateTransform x:Name="AvOuterRot" Angle="0"/>
                </Ellipse.RenderTransform>
              </Ellipse>

              <!-- Counter-rotating Inner Neon Purple -> Cyan ring -->
              <Ellipse x:Name="AvRingInner" Width="90" Height="90" StrokeThickness="2.0" StrokeDashArray="10 6" RenderTransformOrigin="0.5,0.5">
                <Ellipse.Stroke>
                  <LinearGradientBrush StartPoint="1,0" EndPoint="0,1">
                    <GradientStop Color="#C084FC" Offset="0"/>
                    <GradientStop Color="#3EE6FF" Offset="0.55"/>
                    <GradientStop Color="#9A3CF5" Offset="1"/>
                  </LinearGradientBrush>
                </Ellipse.Stroke>
                <Ellipse.Effect>
                  <DropShadowEffect x:Name="AvatarGlowInner" Color="#A855F7" BlurRadius="14" ShadowDepth="0" Opacity="0.82"/>
                </Ellipse.Effect>
                <Ellipse.RenderTransform>
                  <RotateTransform x:Name="AvInnerRot" Angle="90"/>
                </Ellipse.RenderTransform>
              </Ellipse>

              <!-- Circular clipped Kafka Avatar -->
              <Grid Width="78" Height="78">
                <Grid.Clip>
                  <EllipseGeometry Center="39,39" RadiusX="39" RadiusY="39"/>
                </Grid.Clip>
                <Image x:Name="AvatarImg" Width="96" Height="96" Margin="-9" Stretch="UniformToFill"/>
              </Grid>
            </Grid>

            <StackPanel Grid.Column="1" VerticalAlignment="Center">
              <!-- The dark shade lifts the white title off the lens -->
              <TextBlock x:Name="HeroTitleText" Text="KOAXIA TTS" Style="{StaticResource KTextTitle}" Foreground="{DynamicResource ThemeInkHi}">
                <TextBlock.Effect>
                  <DropShadowEffect x:Name="HeroTitleShade" Color="#060912" BlurRadius="18" ShadowDepth="2" Direction="270" Opacity="0.96"/>
                </TextBlock.Effect>
              </TextBlock>

              <!-- Live state. The dot and the words share the state colour: ready, backup voice or offline. -->
              <StackPanel Orientation="Horizontal" VerticalAlignment="Center" Margin="0,4,0,8">
                <Ellipse x:Name="StateDot" Width="8" Height="8" Fill="{DynamicResource ThemeAccent}" Margin="0,0,8,0">
                  <Ellipse.Effect>
                    <DropShadowEffect x:Name="StateDotGlow" Color="#3EE6FF" BlurRadius="10" ShadowDepth="0" Opacity="0.95"/>
                  </Ellipse.Effect>
                </Ellipse>
                <TextBlock x:Name="StateLineText" Text="Checking TTS server..." Foreground="{DynamicResource ThemeInkMuted}"
                           FontFamily="{StaticResource DisplayFont}" FontSize="13" FontWeight="Bold"/>
              </StackPanel>

              <!-- Equalizer (moves while Kafka speaks) and the count of lines each voice has spoken -->
              <StackPanel Orientation="Horizontal" VerticalAlignment="Center">
                <StackPanel Orientation="Horizontal" VerticalAlignment="Bottom" Height="18" Margin="0,0,12,0">
                  <Border x:Name="EqBar0" Width="3.5" Height="6" CornerRadius="1.8" Margin="2,0" VerticalAlignment="Bottom" Background="#3EE6FF"/>
                  <Border x:Name="EqBar1" Width="3.5" Height="11" CornerRadius="1.8" Margin="2,0" VerticalAlignment="Bottom" Background="#48C9FF"/>
                  <Border x:Name="EqBar2" Width="3.5" Height="8" CornerRadius="1.8" Margin="2,0" VerticalAlignment="Bottom" Background="#639BFF"/>
                  <Border x:Name="EqBar3" Width="3.5" Height="15" CornerRadius="1.8" Margin="2,0" VerticalAlignment="Bottom" Background="#8B6EFF"/>
                  <Border x:Name="EqBar4" Width="3.5" Height="10" CornerRadius="1.8" Margin="2,0" VerticalAlignment="Bottom" Background="#A855F7"/>
                  <Border x:Name="EqBar5" Width="3.5" Height="16" CornerRadius="1.8" Margin="2,0" VerticalAlignment="Bottom" Background="#C82E86"/>
                  <Border x:Name="EqBar6" Width="3.5" Height="11" CornerRadius="1.8" Margin="2,0" VerticalAlignment="Bottom" Background="#A855F7"/>
                  <Border x:Name="EqBar7" Width="3.5" Height="14" CornerRadius="1.8" Margin="2,0" VerticalAlignment="Bottom" Background="#8B6EFF"/>
                  <Border x:Name="EqBar8" Width="3.5" Height="8" CornerRadius="1.8" Margin="2,0" VerticalAlignment="Bottom" Background="#639BFF"/>
                  <Border x:Name="EqBar9" Width="3.5" Height="11" CornerRadius="1.8" Margin="2,0" VerticalAlignment="Bottom" Background="#48C9FF"/>
                  <Border x:Name="EqBar10" Width="3.5" Height="6" CornerRadius="1.8" Margin="2,0" VerticalAlignment="Bottom" Background="#3EE6FF"/>
                </StackPanel>
                <TextBlock x:Name="InlineStatsText" Text="Qwen 0  &#x00B7;  Piper 0" Style="{StaticResource KTextMeta}"
                           Foreground="{DynamicResource ThemeInkMuted}" VerticalAlignment="Center"/>
              </StackPanel>
            </StackPanel>
          </Grid>

          <!-- ROW 1: tabs on the left; greeting name, Setup Guide and server restart on the right.
               Both capsules are 36 high and hold 28-high parts: 1 border + 3 padding is a 4px inset all round. -->
          <Grid Grid.Row="1" Margin="0,0,0,12">
            <Grid.ColumnDefinitions>
              <ColumnDefinition Width="Auto"/>
              <ColumnDefinition Width="*"/>
              <ColumnDefinition Width="Auto"/>
            </Grid.ColumnDefinitions>

            <Border x:Name="NavCapsule" Grid.Column="0" Height="36" CornerRadius="18" Padding="3" BorderThickness="1"
                    Background="{DynamicResource ThemeChip}" BorderBrush="{DynamicResource ThemeHairline}">
              <StackPanel Orientation="Horizontal">
                <Button x:Name="TabVoiceBtn" Content="Voice" Style="{StaticResource SegTabBtn}" ToolTip="Voice (Ctrl+1)"/>
                <Button x:Name="TabWowBtn" Content="WoW" Style="{StaticResource SegTabBtn}" ToolTip="WoW Setup (Ctrl+2)"/>
                <Button x:Name="TabToolsBtn" Content="Health" Style="{StaticResource SegTabBtn}" ToolTip="Bridge &amp; Health (Ctrl+3)"/>
                <Button x:Name="TabModelsBtn" Content="Models" Style="{StaticResource SegTabBtn}" ToolTip="Voice Model Swapper (Ctrl+4)"/>
              </StackPanel>
            </Border>

            <Border x:Name="UtilCapsule" Grid.Column="2" Height="36" CornerRadius="18" Padding="12,3,3,3" BorderThickness="1"
                    Background="{DynamicResource ThemeChip}" BorderBrush="{DynamicResource ThemeHairline}">
              <StackPanel Orientation="Horizontal" VerticalAlignment="Center">
                <TextBlock Text="NAME" Style="{StaticResource KTextLabel}" Foreground="{DynamicResource ThemeInkMuted}"
                           VerticalAlignment="Center" Margin="0,0,8,0"/>
                <!-- The kit field at the 28 height of this row's other parts: at its own 36 it would not fit the capsule -->
                <TextBox x:Name="PlayerEditBox" Style="{StaticResource KInput}" Width="88" Height="28" Padding="8,0"
                         Background="{DynamicResource ThemeWell}" Foreground="{DynamicResource ThemeInkHi}"
                         BorderBrush="{DynamicResource ThemeHairline}" CaretBrush="{DynamicResource ThemeAccent}"
                         ToolTip="Your name as Kafka should say it (type it the way it sounds). Press Enter to save."/>
                <Path x:Name="NameSavedBadge" Width="16" Height="16" Data="M3.5,8.5 L6.5,11.5 L12.5,4.5" Stroke="{DynamicResource ThemeOk}"
                      StrokeThickness="2" StrokeStartLineCap="Round" StrokeEndLineCap="Round" StrokeLineJoin="Round"
                      VerticalAlignment="Center" Margin="4,0,0,0" Visibility="Collapsed" ToolTip="Name saved"/>
                <Button x:Name="OpenGuideBtn" Content="Guide" Style="{StaticResource KBtnGhost}" Foreground="{DynamicResource ThemeInk}"
                        Margin="4,0,0,0" ToolTip="Open the Setup Guide"/>
                <Button x:Name="RestartSrvBtn" Content="Restart" Style="{StaticResource KBtnGhost}" Foreground="{DynamicResource ThemeInk}"
                        ToolTip="Start or restart the TTS server"/>
              </StackPanel>
            </Border>
          </Grid>

          <!-- ROW 2: Update Ready banner (collapsed until a newer ready kit-* release with kit.json is live on GitHub) -->
          <Border x:Name="UpdateBanner" Grid.Row="2" Style="{StaticResource KCard}" Padding="14,8" Margin="0,0,0,10"
                  Background="{DynamicResource ThemeGlassRaised}" BorderBrush="{DynamicResource ThemeOk}" Visibility="Collapsed">
            <Grid>
              <Grid.ColumnDefinitions>
                <ColumnDefinition Width="Auto"/>
                <ColumnDefinition Width="*"/>
                <ColumnDefinition Width="Auto"/>
              </Grid.ColumnDefinitions>
              <Ellipse x:Name="UpdateBannerDot" Grid.Column="0" Width="7" Height="7" Fill="{DynamicResource ThemeOk}" VerticalAlignment="Center" Margin="0,0,10,0"/>
              <StackPanel Grid.Column="1" VerticalAlignment="Center" Margin="0,0,10,0">
                <TextBlock x:Name="UpdateBannerTitle" Text="UPDATE READY" Style="{StaticResource KTextLabel}" Foreground="{DynamicResource ThemeOk}"/>
                <TextBlock x:Name="UpdateBannerDesc" Text="A new Koaxia TTS release is ready on GitHub." Style="{StaticResource KTextMeta}" Foreground="{DynamicResource ThemeInk}"/>
              </StackPanel>
              <StackPanel Grid.Column="2" Orientation="Horizontal" VerticalAlignment="Center">
                <Button x:Name="UpdateChannelBtn" Content="ALPHA" Style="{StaticResource KBtnGhost}" Padding="8,0" Margin="0,0,4,0"
                        ToolTip="Current update channel (click to switch between Alpha and Stable)"/>
                <Button x:Name="UpdateNowBtn" Content="DOWNLOAD UPDATE" Style="{StaticResource KBtnGlass}" Height="28" Padding="12,0" Margin="0,0,4,0"
                        ToolTip="Download and install the newest Koaxia TTS update from GitHub"/>
                <Button x:Name="DismissUpdateBtn" Content="x" Style="{StaticResource KBtnGhost}" Padding="8,0" ToolTip="Dismiss"/>
              </StackPanel>
            </Grid>
          </Border>

          <!-- ROW 3: the open tab. Cards are the kit's KCard with padding 18,14 and 12 between them; their fill and
               edge come from the theme brushes. Text inside is set at the kit sizes in the theme inks. -->
          <Grid x:Name="WorkspaceHost" Grid.Row="3">
            <Grid.RenderTransform>
              <TranslateTransform x:Name="WorkspaceSlide" Y="0"/>
            </Grid.RenderTransform>

            <!-- ======================================================== -->
            <!-- TAB 0: VOICE STUDIO (greeting, chat, quick tests, composer) -->
            <!-- ======================================================== -->
            <Grid x:Name="PanelVoice" Visibility="Visible">
              <Grid.RowDefinitions>
                <RowDefinition Height="Auto"/>
                <RowDefinition Height="*"/>
                <RowDefinition Height="Auto"/>
                <RowDefinition Height="Auto"/>
              </Grid.RowDefinitions>

              <!-- The greeting Kafka would speak right now, and a button to hear it -->
              <Border x:Name="GreetingCard" Grid.Row="0" Style="{StaticResource KCard}" Padding="18,14" Margin="0,0,0,12"
                      Background="{DynamicResource ThemeGlass}" BorderBrush="{DynamicResource ThemeEdge}">
                <Grid>
                  <Grid.ColumnDefinitions>
                    <ColumnDefinition Width="*"/>
                    <ColumnDefinition Width="Auto"/>
                  </Grid.ColumnDefinitions>
                  <TextBlock x:Name="GreetingText" Grid.Column="0" Text="Checking Kafka TTS status..." Style="{StaticResource KTextBody}"
                             Foreground="{DynamicResource ThemeInk}" VerticalAlignment="Center" Margin="0,0,16,0"/>
                  <Button x:Name="PlayGreetingBtn" Grid.Column="1" Style="{StaticResource KBtnGlass}" VerticalAlignment="Center"
                          Foreground="{DynamicResource ThemeInkHi}" Background="{DynamicResource ThemeGlassRaised}" BorderBrush="{DynamicResource ThemeEdge}"
                          ToolTip="Hear this greeting in Kafka's voice">
                    <StackPanel Orientation="Horizontal" VerticalAlignment="Center">
                      <Path Width="8" Height="10" Stretch="Uniform" Fill="{Binding Foreground, RelativeSource={RelativeSource AncestorType=Button}}"
                            Data="M1,0 L10,5.5 L1,11 Z" Margin="0,0,8,0"/>
                      <TextBlock Text="PLAY GREETING" VerticalAlignment="Center"/>
                    </StackPanel>
                  </Button>
                </Grid>
              </Border>

              <!-- The chat: what was typed and how Kafka answered. Bubbles are added by Add-ChatBubble. -->
              <Border x:Name="ChatStageCard" Grid.Row="1" Style="{StaticResource KCard}" Padding="18,14" Margin="0,0,0,12"
                      Background="{DynamicResource ThemeGlass}" BorderBrush="{DynamicResource ThemeEdge}">
                <Grid>
                  <Grid.RowDefinitions>
                    <RowDefinition Height="Auto"/>
                    <RowDefinition Height="*"/>
                  </Grid.RowDefinitions>
                  <Grid Grid.Row="0" Margin="0,0,0,8">
                    <StackPanel Orientation="Horizontal" VerticalAlignment="Center">
                      <TextBlock x:Name="ChatHeaderLabel" Text="VOICE CHAT" Style="{StaticResource KTextLabel}"
                                 Foreground="{DynamicResource ThemeInkMuted}" VerticalAlignment="Center"/>
                      <TextBlock x:Name="SpeakFeedback" Text="Ready" Style="{StaticResource KTextMeta}"
                                 Foreground="{DynamicResource ThemeInkMuted}" VerticalAlignment="Center" Margin="12,0,0,0"/>
                    </StackPanel>
                    <!-- Pulled 12 right so the word, not the button's padding, lines up with the card's content edge -->
                    <Button x:Name="ClearChatBtn" Content="Clear" Style="{StaticResource KBtnGhost}" Foreground="{DynamicResource ThemeInk}"
                            HorizontalAlignment="Right" Margin="0,0,-12,0" ToolTip="Clear the chat"/>
                  </Grid>
                  <TextBlock x:Name="ChatEmptyHint" Grid.Row="1" Text="Nothing said yet. Type a line below and press Enter."
                             Style="{StaticResource KTextMeta}" Foreground="{DynamicResource ThemeInkMuted}"
                             HorizontalAlignment="Center" VerticalAlignment="Center" Visibility="Collapsed"/>
                  <ScrollViewer x:Name="ChatScroll" Grid.Row="1" VerticalScrollBarVisibility="Auto" HorizontalScrollBarVisibility="Disabled">
                    <ScrollViewer.Resources>
                      <!-- The kit's scroll thumb is white glass, which cannot be seen on the light card: this one is drawn in ink -->
                      <Style x:Key="ChatScrollThumb" TargetType="Thumb">
                        <Setter Property="Template">
                          <Setter.Value>
                            <ControlTemplate TargetType="Thumb">
                              <Border x:Name="thumbBd" Background="{DynamicResource ThemeInkMuted}" Opacity="0.5" CornerRadius="3" Margin="2,1"/>
                              <ControlTemplate.Triggers>
                                <Trigger Property="IsMouseOver" Value="True">
                                  <Setter TargetName="thumbBd" Property="Opacity" Value="0.85"/>
                                </Trigger>
                                <Trigger Property="IsDragging" Value="True">
                                  <Setter TargetName="thumbBd" Property="Opacity" Value="1"/>
                                </Trigger>
                              </ControlTemplate.Triggers>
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
                                    <Thumb Style="{StaticResource ChatScrollThumb}" MinHeight="28"/>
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
                    </ScrollViewer.Resources>
                    <StackPanel x:Name="ChatList"/>
                  </ScrollViewer>
                </Grid>
              </Border>

              <!-- Ready-made lines that show off raid icons, item links and a countdown -->
              <StackPanel Grid.Row="2" Orientation="Horizontal" Margin="0,0,0,12">
                <TextBlock Text="QUICK TEST" Style="{StaticResource KTextLabel}" Foreground="{DynamicResource ThemeInkMuted}"
                           VerticalAlignment="Center" Margin="0,0,12,0"/>
                <Button x:Name="PresetRaidBtn" Content="Raid callout" Style="{StaticResource KBtnChip}" Margin="0,0,8,0"
                        Foreground="{DynamicResource ThemeInk}" Background="{DynamicResource ThemeChip}" BorderBrush="{DynamicResource ThemeHairline}"/>
                <Button x:Name="PresetItemBtn" Content="Thunderfury" Style="{StaticResource KBtnChip}" Margin="0,0,8,0"
                        Foreground="{DynamicResource ThemeInk}" Background="{DynamicResource ThemeChip}" BorderBrush="{DynamicResource ThemeHairline}"/>
                <Button x:Name="PresetPullBtn" Content="Pull timer" Style="{StaticResource KBtnChip}" Margin="0,0,8,0"
                        Foreground="{DynamicResource ThemeInk}" Background="{DynamicResource ThemeChip}" BorderBrush="{DynamicResource ThemeHairline}"/>
                <Button x:Name="PresetWelcomeBtn" Content="Guild whisper" Style="{StaticResource KBtnChip}"
                        Foreground="{DynamicResource ThemeInk}" Background="{DynamicResource ThemeChip}" BorderBrush="{DynamicResource ThemeHairline}"/>
              </StackPanel>

              <!-- Composer: one capsule holding the text box, Stop and Speak. Its hairline turns to the accent colour
                   while the text box has the keyboard (set in script). Radius 23 = the 18 of the Speak button plus the 5
                   between it and the capsule's edge (4 padding + 1 border), so the two curves run parallel. -->
              <Border x:Name="ComposerShell" Grid.Row="3" CornerRadius="23" Padding="16,4,4,4" BorderThickness="1" SnapsToDevicePixels="True"
                      Background="{DynamicResource ThemeWell}" BorderBrush="{DynamicResource ThemeHairline}">
                <Grid>
                  <Grid.ColumnDefinitions>
                    <ColumnDefinition Width="*"/>
                    <ColumnDefinition Width="Auto"/>
                    <ColumnDefinition Width="Auto"/>
                  </Grid.ColumnDefinitions>
                  <TextBox x:Name="SpeakInput" Grid.Column="0" Style="{StaticResource ComposerInput}" Margin="0,0,8,0"
                           Foreground="{DynamicResource ThemeInkHi}" CaretBrush="{DynamicResource ThemeAccent}"
                           Tag="Type a line for Kafka to say, then press Enter"/>
                  <Button x:Name="StopSpeakBtn" Grid.Column="1" Style="{StaticResource KBtnIcon}" Margin="0,0,8,0" IsEnabled="False"
                          Foreground="{DynamicResource ThemeBad}" Background="{DynamicResource ThemeChip}" BorderBrush="{DynamicResource ThemeHairline}"
                          ToolTip="Stop speaking (Esc)">
                    <Rectangle Width="10" Height="10" RadiusX="2" RadiusY="2" Fill="{Binding Foreground, RelativeSource={RelativeSource AncestorType=Button}}"/>
                  </Button>
                  <Button x:Name="SpeakBtn" Grid.Column="2" Style="{StaticResource KBtnPrimary}" ToolTip="Speak this line (Enter)">
                    <StackPanel Orientation="Horizontal" VerticalAlignment="Center">
                      <Path Width="8" Height="10" Stretch="Uniform" Fill="#FFFFFF" Data="M1,0 L10,5.5 L1,11 Z" Margin="0,0,8,0"/>
                      <TextBlock Text="SPEAK" VerticalAlignment="Center"/>
                    </StackPanel>
                  </Button>
                </Grid>
              </Border>
            </Grid>

            <!-- ======================================================== -->
            <!-- TAB 1: WOW SETUP (the three steps, then the lexicon)     -->
            <!-- ======================================================== -->
            <Grid x:Name="PanelWow" Visibility="Collapsed">
              <Grid.RowDefinitions>
                <RowDefinition Height="Auto"/>
                <RowDefinition Height="*"/>
                <RowDefinition Height="Auto"/>
              </Grid.RowDefinitions>

              <Grid Grid.Row="0" Margin="0,0,0,12">
                <StackPanel VerticalAlignment="Center">
                  <TextBlock Text="World of Warcraft setup" Style="{StaticResource KTextHeading}" Foreground="{DynamicResource ThemeInkHi}"/>
                  <TextBlock Text="Three steps to hear Kafka inside Spoken Players." Style="{StaticResource KTextMeta}"
                             Foreground="{DynamicResource ThemeInkMuted}" Margin="0,4,0,0"/>
                </StackPanel>
                <Button x:Name="CopySpBtn" Style="{StaticResource KBtnGlass}" MinWidth="112" HorizontalAlignment="Right" VerticalAlignment="Center"
                        Foreground="{DynamicResource ThemeInkHi}" Background="{DynamicResource ThemeGlassRaised}" BorderBrush="{DynamicResource ThemeEdge}"
                        ToolTip="Copy /sp, then paste it into WoW chat">
                  <TextBlock x:Name="CopySpLabel" Text="COPY /sp"/>
                </Button>
              </Grid>

              <!-- Steps 01 to 03: a real sequence, so the numbers stay. Three equal cards, 12 apart.
                   Their sentences are set at 11 on a 16 line so the longest step text fits a 208px card. -->
              <Grid Grid.Row="1" Margin="0,0,0,12">
                <Grid.ColumnDefinitions>
                  <ColumnDefinition Width="*"/>
                  <ColumnDefinition Width="12"/>
                  <ColumnDefinition Width="*"/>
                  <ColumnDefinition Width="12"/>
                  <ColumnDefinition Width="*"/>
                </Grid.ColumnDefinitions>

                <Border x:Name="WowStep1Card" Grid.Column="0" Style="{StaticResource KCard}" Padding="18,14"
                        Background="{DynamicResource ThemeGlass}" BorderBrush="{DynamicResource ThemeEdge}">
                  <Grid>
                    <Grid.RowDefinitions>
                      <RowDefinition Height="Auto"/>
                      <RowDefinition Height="Auto"/>
                      <RowDefinition Height="*"/>
                      <RowDefinition Height="Auto"/>
                    </Grid.RowDefinitions>
                    <Grid Grid.Row="0" Margin="0,0,0,8">
                      <Grid.ColumnDefinitions>
                        <ColumnDefinition Width="Auto"/>
                        <ColumnDefinition Width="*"/>
                      </Grid.ColumnDefinitions>
                      <TextBlock Grid.Column="0" Text="01" Foreground="{DynamicResource ThemeInkFaint}" FontFamily="{StaticResource DisplayFont}" FontSize="20" FontWeight="Black"/>
                      <!-- What was found on this PC: set by Update-WowAddonDetection, colour and word together -->
                      <TextBlock x:Name="AddonStatusBadge" Grid.Column="1" Text="CHECKING" Style="{StaticResource KTextLabel}"
                                 Foreground="{DynamicResource ThemeInkMuted}" HorizontalAlignment="Right" VerticalAlignment="Center"
                                 TextTrimming="CharacterEllipsis" Margin="8,0,0,0"/>
                    </Grid>
                    <TextBlock x:Name="AddonStepTitle" Grid.Row="1" Text="Install the addon" Style="{StaticResource KTextHeading}" FontSize="13"
                               Foreground="{DynamicResource ThemeInkHi}" TextTrimming="CharacterEllipsis" Margin="0,0,0,4"/>
                    <TextBlock x:Name="AddonStepDesc" Grid.Row="2" Style="{StaticResource KTextBody}" FontSize="11" LineHeight="16"
                               Foreground="{DynamicResource ThemeInk}" TextTrimming="CharacterEllipsis"
                               Text="Install Spoken Players - Chat TTS from CurseForge. If you use the Voicepack, install that first."/>
                    <Button x:Name="CurseBtn" Grid.Row="3" Content="CURSEFORGE" Style="{StaticResource KBtnPrimary}" HorizontalAlignment="Left" Margin="0,12,0,0"
                            ToolTip="Open the Spoken Players page on CurseForge"/>
                  </Grid>
                </Border>

                <Border Grid.Column="2" Style="{StaticResource KCard}" Padding="18,14"
                        Background="{DynamicResource ThemeGlass}" BorderBrush="{DynamicResource ThemeEdge}">
                  <Grid>
                    <Grid.RowDefinitions>
                      <RowDefinition Height="Auto"/>
                      <RowDefinition Height="Auto"/>
                      <RowDefinition Height="*"/>
                    </Grid.RowDefinitions>
                    <TextBlock Grid.Row="0" Text="02" Foreground="{DynamicResource ThemeInkFaint}" FontFamily="{StaticResource DisplayFont}" FontSize="20" FontWeight="Black" Margin="0,0,0,8"/>
                    <TextBlock Grid.Row="1" Text="Restart WoW" Style="{StaticResource KTextHeading}" FontSize="13"
                               Foreground="{DynamicResource ThemeInkHi}" Margin="0,0,0,4"/>
                    <TextBlock Grid.Row="2" Style="{StaticResource KTextBody}" FontSize="11" LineHeight="16"
                               Foreground="{DynamicResource ThemeInk}" TextTrimming="CharacterEllipsis"
                               Text="Close World of Warcraft completely, then start it again. WoW only reads the list of Windows voices when it starts."/>
                  </Grid>
                </Border>

                <Border Grid.Column="4" Style="{StaticResource KCard}" Padding="18,14"
                        Background="{DynamicResource ThemeGlass}" BorderBrush="{DynamicResource ThemeEdge}">
                  <Grid>
                    <Grid.RowDefinitions>
                      <RowDefinition Height="Auto"/>
                      <RowDefinition Height="Auto"/>
                      <RowDefinition Height="*"/>
                      <RowDefinition Height="Auto"/>
                    </Grid.RowDefinitions>
                    <TextBlock Grid.Row="0" Text="03" Foreground="{DynamicResource ThemeInkFaint}" FontFamily="{StaticResource DisplayFont}" FontSize="20" FontWeight="Black" Margin="0,0,0,8"/>
                    <TextBlock Grid.Row="1" Text="Pick Kafka" Style="{StaticResource KTextHeading}" FontSize="13"
                               Foreground="{DynamicResource ThemeInkHi}" Margin="0,0,0,4"/>
                    <TextBlock x:Name="WowPickStepText" Grid.Row="2" Style="{StaticResource KTextBody}" FontSize="11" LineHeight="16"
                               Foreground="{DynamicResource ThemeInk}" TextTrimming="CharacterEllipsis"
                               Text="Type /sp in WoW chat and select 'Spoken Players Kafka'. It is also under Esc &gt; Options &gt; Accessibility &gt; TTS."/>
                    <!-- The exact voice name to look for in WoW's list, shown as a small tag -->
                    <Border Grid.Row="3" CornerRadius="8" Padding="8,4" Margin="0,12,0,0" HorizontalAlignment="Left" BorderThickness="1"
                            Background="{DynamicResource ThemeWell}" BorderBrush="{DynamicResource ThemeHairline}" ToolTip="The voice to pick in WoW">
                      <TextBlock x:Name="WowVoiceBadge" Text="Spoken Players Kafka" Style="{StaticResource KTextMeta}"
                                 Foreground="{DynamicResource ThemeInkHi}" TextTrimming="CharacterEllipsis"/>
                    </Border>
                  </Grid>
                </Border>
              </Grid>

              <!-- Pronunciation fixes (server\lexicon.txt, opened in Notepad) -->
              <Border x:Name="LexiconCard" Grid.Row="2" Style="{StaticResource KCard}" Padding="18,14"
                      Background="{DynamicResource ThemeGlass}" BorderBrush="{DynamicResource ThemeEdge}">
                <Grid>
                  <Grid.ColumnDefinitions>
                    <ColumnDefinition Width="*"/>
                    <ColumnDefinition Width="Auto"/>
                  </Grid.ColumnDefinitions>
                  <StackPanel Grid.Column="0" VerticalAlignment="Center" Margin="0,0,16,0">
                    <TextBlock Text="Custom pronunciations" Style="{StaticResource KTextHeading}" FontSize="13" Foreground="{DynamicResource ThemeInkHi}"/>
                    <TextBlock Style="{StaticResource KTextBody}" FontSize="11" LineHeight="16" Foreground="{DynamicResource ThemeInk}" Margin="0,4,0,0"
                               Text="Teach Kafka how to say guild, raid and player names (&lt;YourName&gt; = &lt;how it sounds&gt;) in lexicon.txt. It applies from the next spoken line."/>
                  </StackPanel>
                  <Button x:Name="LexiconBtn" Grid.Column="1" Content="EDIT LEXICON" Style="{StaticResource KBtnGlass}" VerticalAlignment="Center"
                          Foreground="{DynamicResource ThemeInkHi}" Background="{DynamicResource ThemeGlassRaised}" BorderBrush="{DynamicResource ThemeEdge}"
                          ToolTip="Open lexicon.txt in Notepad"/>
                </Grid>
              </Border>
            </Grid>

            <!-- ======================================================== -->
            <!-- TAB 2: BRIDGE AND HEALTH (the three voices, PC checks, tools) -->
            <!-- ======================================================== -->
            <Grid x:Name="PanelTools" Visibility="Collapsed">
              <Grid.RowDefinitions>
                <RowDefinition Height="Auto"/>
                <RowDefinition Height="*"/>
                <RowDefinition Height="Auto"/>
              </Grid.RowDefinitions>

              <!-- The three ways a line gets spoken. Each dot is that voice's ring colour, so these cards are also the
                   key to the rings around Kafka. Update-LiveStatus raises the live one and shows its ACTIVE word. -->
              <Grid Grid.Row="0" Margin="0,0,0,12">
                <Grid.ColumnDefinitions>
                  <ColumnDefinition Width="*"/>
                  <ColumnDefinition Width="12"/>
                  <ColumnDefinition Width="*"/>
                  <ColumnDefinition Width="12"/>
                  <ColumnDefinition Width="*"/>
                </Grid.ColumnDefinitions>

                <Border x:Name="TierQwenCard" Grid.Column="0" Style="{StaticResource KCard}" Padding="18,14"
                        Background="{DynamicResource ThemeGlass}" BorderBrush="{DynamicResource ThemeEdge}">
                  <StackPanel>
                    <Grid Height="16">
                      <Ellipse Width="8" Height="8" HorizontalAlignment="Left" VerticalAlignment="Center">
                        <Ellipse.Fill>
                          <LinearGradientBrush StartPoint="0,0" EndPoint="1,1">
                            <GradientStop Color="#3EE6FF" Offset="0"/>
                            <GradientStop Color="#A855F7" Offset="1"/>
                          </LinearGradientBrush>
                        </Ellipse.Fill>
                      </Ellipse>
                      <TextBlock x:Name="TierQwenTag" Text="ACTIVE" Style="{StaticResource KTextLabel}" Foreground="{DynamicResource ThemeBrand}"
                                 HorizontalAlignment="Right" VerticalAlignment="Center" Visibility="Collapsed"/>
                    </Grid>
                    <TextBlock Text="Kafka's voice (GPU)" Style="{StaticResource KTextHeading}" FontSize="13"
                               Foreground="{DynamicResource ThemeInkHi}" Margin="0,8,0,0"/>
                    <TextBlock Text="Qwen3-TTS 1.7B on the NVIDIA GPU. Blue-violet ring." Style="{StaticResource KTextMeta}" TextWrapping="Wrap" LineHeight="16"
                               Foreground="{DynamicResource ThemeInkMuted}" Margin="0,4,0,0"/>
                  </StackPanel>
                </Border>

                <Border x:Name="TierPiperCard" Grid.Column="2" Style="{StaticResource KCard}" Padding="18,14"
                        Background="{DynamicResource ThemeGlass}" BorderBrush="{DynamicResource ThemeEdge}">
                  <StackPanel>
                    <Grid Height="16">
                      <Ellipse Width="8" Height="8" Fill="#F5B726" HorizontalAlignment="Left" VerticalAlignment="Center"/>
                      <TextBlock x:Name="TierPiperTag" Text="ACTIVE" Style="{StaticResource KTextLabel}" Foreground="{DynamicResource ThemeBrand}"
                                 HorizontalAlignment="Right" VerticalAlignment="Center" Visibility="Collapsed"/>
                    </Grid>
                    <TextBlock Text="Backup voice (CPU)" Style="{StaticResource KTextHeading}" FontSize="13"
                               Foreground="{DynamicResource ThemeInkHi}" Margin="0,8,0,0"/>
                    <TextBlock Text="Piper speaks while Kafka warms up. Amber ring." Style="{StaticResource KTextMeta}" TextWrapping="Wrap" LineHeight="16"
                               Foreground="{DynamicResource ThemeInkMuted}" Margin="0,4,0,0"/>
                  </StackPanel>
                </Border>

                <Border x:Name="TierWinCard" Grid.Column="4" Style="{StaticResource KCard}" Padding="18,14"
                        Background="{DynamicResource ThemeGlass}" BorderBrush="{DynamicResource ThemeEdge}">
                  <StackPanel>
                    <Grid Height="16">
                      <Ellipse Width="8" Height="8" Fill="#FF4265" HorizontalAlignment="Left" VerticalAlignment="Center"/>
                      <TextBlock x:Name="TierWinTag" Text="ACTIVE" Style="{StaticResource KTextLabel}" Foreground="{DynamicResource ThemeBrand}"
                                 HorizontalAlignment="Right" VerticalAlignment="Center" Visibility="Collapsed"/>
                    </Grid>
                    <TextBlock Text="Auto-wake" Style="{StaticResource KTextHeading}" FontSize="13"
                               Foreground="{DynamicResource ThemeInkHi}" Margin="0,8,0,0"/>
                    <TextBlock Text="Backup speech while the server wakes. Red ring." Style="{StaticResource KTextMeta}" TextWrapping="Wrap" LineHeight="16"
                               Foreground="{DynamicResource ThemeInkMuted}" Margin="0,4,0,0"/>
                  </StackPanel>
                </Border>
              </Grid>

              <!-- Six checks of this PC. Each row is a glyph and a sentence under a hairline: Set-CheckBadge draws a
                   tick or an exclamation mark, so pass and fail differ by shape as well as colour. -->
              <Border x:Name="HealthCard" Grid.Row="1" Style="{StaticResource KCard}" Padding="18,14" Margin="0,0,0,12"
                      Background="{DynamicResource ThemeGlass}" BorderBrush="{DynamicResource ThemeEdge}">
                <Grid>
                  <Grid.RowDefinitions>
                    <RowDefinition Height="Auto"/>
                    <RowDefinition Height="*"/>
                    <RowDefinition Height="Auto"/>
                  </Grid.RowDefinitions>
                  <Grid Grid.Row="0" Margin="0,0,0,12">
                    <TextBlock Text="Windows voice health" Style="{StaticResource KTextHeading}" FontSize="13" Foreground="{DynamicResource ThemeInkHi}"/>
                    <TextBlock x:Name="HealthSummaryText" Text="Checking this PC..." Style="{StaticResource KTextMeta}"
                               Foreground="{DynamicResource ThemeInkMuted}" HorizontalAlignment="Right" VerticalAlignment="Center"/>
                  </Grid>

                  <UniformGrid Grid.Row="1" Columns="2" Rows="3">
                    <Border BorderThickness="0,1,0,0" BorderBrush="{DynamicResource ThemeHairline}" Margin="0,0,12,0">
                      <Grid VerticalAlignment="Center">
                        <Grid.ColumnDefinitions>
                          <ColumnDefinition Width="Auto"/>
                          <ColumnDefinition Width="*"/>
                        </Grid.ColumnDefinitions>
                        <Path x:Name="ChkMark0" Grid.Column="0" Width="16" Height="16" Data="M5,8 L11,8" Stroke="{DynamicResource ThemeInkFaint}" StrokeThickness="2"
                              StrokeStartLineCap="Round" StrokeEndLineCap="Round" StrokeLineJoin="Round" VerticalAlignment="Center" Margin="0,0,8,0"/>
                        <TextBlock x:Name="ChkText0" Grid.Column="1" Text="64-bit SAPI registered (WoW)" Style="{StaticResource KTextBody}"
                                   Foreground="{DynamicResource ThemeInk}" VerticalAlignment="Center"/>
                      </Grid>
                    </Border>
                    <Border BorderThickness="0,1,0,0" BorderBrush="{DynamicResource ThemeHairline}" Margin="12,0,0,0">
                      <Grid VerticalAlignment="Center">
                        <Grid.ColumnDefinitions>
                          <ColumnDefinition Width="Auto"/>
                          <ColumnDefinition Width="*"/>
                        </Grid.ColumnDefinitions>
                        <Path x:Name="ChkMark1" Grid.Column="0" Width="16" Height="16" Data="M5,8 L11,8" Stroke="{DynamicResource ThemeInkFaint}" StrokeThickness="2"
                              StrokeStartLineCap="Round" StrokeEndLineCap="Round" StrokeLineJoin="Round" VerticalAlignment="Center" Margin="0,0,8,0"/>
                        <TextBlock x:Name="ChkText1" Grid.Column="1" Text="Rust COM engine (kafka_sapi.dll)" Style="{StaticResource KTextBody}"
                                   Foreground="{DynamicResource ThemeInk}" VerticalAlignment="Center"/>
                      </Grid>
                    </Border>
                    <Border BorderThickness="0,1,0,0" BorderBrush="{DynamicResource ThemeHairline}" Margin="0,0,12,0">
                      <Grid VerticalAlignment="Center">
                        <Grid.ColumnDefinitions>
                          <ColumnDefinition Width="Auto"/>
                          <ColumnDefinition Width="*"/>
                        </Grid.ColumnDefinitions>
                        <Path x:Name="ChkMark2" Grid.Column="0" Width="16" Height="16" Data="M5,8 L11,8" Stroke="{DynamicResource ThemeInkFaint}" StrokeThickness="2"
                              StrokeStartLineCap="Round" StrokeEndLineCap="Round" StrokeLineJoin="Round" VerticalAlignment="Center" Margin="0,0,8,0"/>
                        <TextBlock x:Name="ChkText2" Grid.Column="1" Text="Authenticode signature valid" Style="{StaticResource KTextBody}"
                                   Foreground="{DynamicResource ThemeInk}" VerticalAlignment="Center"/>
                      </Grid>
                    </Border>
                    <Border BorderThickness="0,1,0,0" BorderBrush="{DynamicResource ThemeHairline}" Margin="12,0,0,0">
                      <Grid VerticalAlignment="Center">
                        <Grid.ColumnDefinitions>
                          <ColumnDefinition Width="Auto"/>
                          <ColumnDefinition Width="*"/>
                        </Grid.ColumnDefinitions>
                        <Path x:Name="ChkMark3" Grid.Column="0" Width="16" Height="16" Data="M5,8 L11,8" Stroke="{DynamicResource ThemeInkFaint}" StrokeThickness="2"
                              StrokeStartLineCap="Round" StrokeEndLineCap="Round" StrokeLineJoin="Round" VerticalAlignment="Center" Margin="0,0,8,0"/>
                        <TextBlock x:Name="ChkText3" Grid.Column="1" Text="Per-PC signing cert trusted" Style="{StaticResource KTextBody}"
                                   Foreground="{DynamicResource ThemeInk}" VerticalAlignment="Center"/>
                      </Grid>
                    </Border>
                    <Border BorderThickness="0,1,0,0" BorderBrush="{DynamicResource ThemeHairline}" Margin="0,0,12,0">
                      <Grid VerticalAlignment="Center">
                        <Grid.ColumnDefinitions>
                          <ColumnDefinition Width="Auto"/>
                          <ColumnDefinition Width="*"/>
                        </Grid.ColumnDefinitions>
                        <Path x:Name="ChkMark4" Grid.Column="0" Width="16" Height="16" Data="M5,8 L11,8" Stroke="{DynamicResource ThemeInkFaint}" StrokeThickness="2"
                              StrokeStartLineCap="Round" StrokeEndLineCap="Round" StrokeLineJoin="Round" VerticalAlignment="Center" Margin="0,0,8,0"/>
                        <TextBlock x:Name="ChkText4" Grid.Column="1" Text="Windows lists Kafka voice" Style="{StaticResource KTextBody}"
                                   Foreground="{DynamicResource ThemeInk}" VerticalAlignment="Center"/>
                      </Grid>
                    </Border>
                    <Border BorderThickness="0,1,0,0" BorderBrush="{DynamicResource ThemeHairline}" Margin="12,0,0,0">
                      <Grid VerticalAlignment="Center">
                        <Grid.ColumnDefinitions>
                          <ColumnDefinition Width="Auto"/>
                          <ColumnDefinition Width="*"/>
                        </Grid.ColumnDefinitions>
                        <Path x:Name="ChkMark5" Grid.Column="0" Width="16" Height="16" Data="M5,8 L11,8" Stroke="{DynamicResource ThemeInkFaint}" StrokeThickness="2"
                              StrokeStartLineCap="Round" StrokeEndLineCap="Round" StrokeLineJoin="Round" VerticalAlignment="Center" Margin="0,0,8,0"/>
                        <TextBlock x:Name="ChkText5" Grid.Column="1" Text="WoW allowed to list voices" Style="{StaticResource KTextBody}"
                                   Foreground="{DynamicResource ThemeInk}" VerticalAlignment="Center"/>
                      </Grid>
                    </Border>
                  </UniformGrid>

                  <!-- The path a chat line takes from WoW to the server; the script writes the real port into it -->
                  <TextBlock x:Name="PipelineText" Grid.Row="2" Style="{StaticResource KTextMeta}" Foreground="{DynamicResource ThemeInkMuted}"
                             TextTrimming="CharacterEllipsis" Margin="0,12,0,0"
                             Text="Spoken Players &#x2192; 64-bit SAPI 5 &#x2192; signed kafka_sapi.dll &#x2192; 127.0.0.1:41729 (Qwen / Piper)"/>
                </Grid>
              </Border>

              <!-- Tools: four equal buttons, 8 apart. Kafka Doctor is this tab's one primary action. -->
              <Grid Grid.Row="2">
                <Grid.ColumnDefinitions>
                  <ColumnDefinition Width="*"/>
                  <ColumnDefinition Width="8"/>
                  <ColumnDefinition Width="*"/>
                  <ColumnDefinition Width="8"/>
                  <ColumnDefinition Width="*"/>
                  <ColumnDefinition Width="8"/>
                  <ColumnDefinition Width="*"/>
                </Grid.ColumnDefinitions>
                <Button x:Name="ToolDoctorBtn" Grid.Column="0" Content="KAFKA DOCTOR" Style="{StaticResource KBtnPrimary}"
                        ToolTip="Check every part of the voice and write a report to the desktop"/>
                <Button x:Name="ToolConsoleBtn" Grid.Column="2" Content="VOICE CONSOLE" Style="{StaticResource KBtnGlass}"
                        Foreground="{DynamicResource ThemeInkHi}" Background="{DynamicResource ThemeGlassRaised}" BorderBrush="{DynamicResource ThemeEdge}"
                        ToolTip="Speak a test line the way WoW does and print a short report"/>
                <Button x:Name="ToolLogsBtn" Grid.Column="4" Content="OPEN LOGS" Style="{StaticResource KBtnGlass}"
                        Foreground="{DynamicResource ThemeInkHi}" Background="{DynamicResource ThemeGlassRaised}" BorderBrush="{DynamicResource ThemeEdge}"
                        ToolTip="Open the folder that holds the log files"/>
                <Button x:Name="ToolSimBtn" Grid.Column="6" Content="SIMULATE WOW" Style="{StaticResource KBtnGlass}"
                        Foreground="{DynamicResource ThemeInkHi}" Background="{DynamicResource ThemeGlassRaised}" BorderBrush="{DynamicResource ThemeEdge}"
                        ToolTip="Drive the voice the way WoW and Spoken Players do, without WoW"/>
              </Grid>
            </Grid>

            <!-- ========================================================== -->
            <!-- TAB 3: MODELS (Hugging Face Voice Model Swapper + Offload) -->
            <!-- ========================================================== -->
            <!-- The tab scrolls: the three models, then voice stability and memory, then the Hugging Face search -->
            <ScrollViewer x:Name="PanelModels" Visibility="Collapsed" VerticalScrollBarVisibility="Auto" HorizontalScrollBarVisibility="Disabled"
                          Focusable="False">
             <StackPanel Margin="0,0,10,0">
              <Grid Margin="2,0,2,12">
                <StackPanel>
                  <TextBlock Text="Voice model swapper" Style="{StaticResource KTextHeading}" Foreground="{DynamicResource ThemeInkHi}"/>
                  <TextBlock Text="Hot-swap Kafka models from Hugging Face. Switching offloads 100% of the old model's VRAM."
                             Style="{StaticResource KTextMeta}" Foreground="{DynamicResource ThemeInkMuted}" Margin="0,3,0,0"/>
                </StackPanel>
                <TextBlock x:Name="ModelsNoteText" Text="1 active  &#x00B7;  Piper covers swaps" Style="{StaticResource KTextMeta}"
                           Foreground="{DynamicResource ThemeAccent}" HorizontalAlignment="Right" VerticalAlignment="Top" Margin="0,2,0,0"/>
              </Grid>

              <!-- Model Card 0: Qwen3-TTS 1.7B -->
              <Border x:Name="ModelCard0" Style="{StaticResource KCard}" Padding="16,12" Margin="0,0,0,10"
                      Background="{DynamicResource ThemeGlassRaised}" BorderBrush="{DynamicResource ThemeEdge}">
                <Grid>
                  <Grid.ColumnDefinitions>
                    <ColumnDefinition Width="*"/>
                    <ColumnDefinition Width="Auto"/>
                  </Grid.ColumnDefinitions>
                  <StackPanel Grid.Column="0" VerticalAlignment="Center" Margin="0,0,12,0">
                    <StackPanel Orientation="Horizontal" VerticalAlignment="Center">
                      <TextBlock x:Name="ModelName0" Text="Qwen3-TTS 1.7B" Style="{StaticResource KTextHeading}" FontSize="13" Foreground="{DynamicResource ThemeInkHi}"/>
                      <TextBlock x:Name="ModelBadge0" Text="HERO QUALITY" Style="{StaticResource KTextLabel}" Foreground="{DynamicResource ThemeAccent}" VerticalAlignment="Center" Margin="10,0,0,0"/>
                      <TextBlock x:Name="ModelSpec0" Text="4.2 GB VRAM  &#x00B7;  1.7x RT" Style="{StaticResource KTextMeta}" Foreground="{DynamicResource ThemeInkMuted}" VerticalAlignment="Center" Margin="10,0,0,0"/>
                    </StackPanel>
                    <TextBlock x:Name="ModelDesc0" Text="Richest Kafka likeness and emotional delivery (bundled default)." Style="{StaticResource KTextMeta}" Foreground="{DynamicResource ThemeInk}" Margin="0,4,0,0" TextTrimming="CharacterEllipsis"/>
                    <Grid x:Name="ModelProgRow0" Margin="0,6,0,0" Visibility="Collapsed">
                      <Grid.RowDefinitions><RowDefinition Height="Auto"/><RowDefinition Height="Auto"/></Grid.RowDefinitions>
                      <Border Grid.Row="0" Height="4" CornerRadius="2" Background="#24314A" ClipToBounds="True">
                        <Border x:Name="ModelProgFill0" HorizontalAlignment="Left" Width="12" Height="4" CornerRadius="2" Background="{DynamicResource ThemeAccent}"/>
                      </Border>
                      <TextBlock x:Name="ModelProgText0" Grid.Row="1" Text="Downloading..." Style="{StaticResource KTextMeta}" Foreground="{DynamicResource ThemeAccent}" Margin="0,3,0,0"/>
                    </Grid>
                  </StackPanel>
                  <StackPanel Grid.Column="1" Orientation="Horizontal" VerticalAlignment="Center">
                    <Button x:Name="ModelDelBtn0" Content="Remove" Style="{StaticResource KBtnGhost}" Padding="8,0" Margin="0,0,6,0" Visibility="Collapsed" ToolTip="Delete downloaded model files to free disk space"/>
                    <Button x:Name="ModelActBtn0" Content="ACTIVE" Style="{StaticResource KBtnGlass}" Height="32" MinWidth="104" Padding="14,0" ToolTip="Switch to or download this model"/>
                  </StackPanel>
                </Grid>
              </Border>

              <!-- Model Card 1: Qwen3-TTS 0.6B -->
              <Border x:Name="ModelCard1" Style="{StaticResource KCard}" Padding="16,12" Margin="0,0,0,10"
                      Background="{DynamicResource ThemeGlass}" BorderBrush="{DynamicResource ThemeEdge}">
                <Grid>
                  <Grid.ColumnDefinitions>
                    <ColumnDefinition Width="*"/>
                    <ColumnDefinition Width="Auto"/>
                  </Grid.ColumnDefinitions>
                  <StackPanel Grid.Column="0" VerticalAlignment="Center" Margin="0,0,12,0">
                    <StackPanel Orientation="Horizontal" VerticalAlignment="Center">
                      <TextBlock x:Name="ModelName1" Text="Qwen3-TTS 0.6B" Style="{StaticResource KTextHeading}" FontSize="13" Foreground="{DynamicResource ThemeInkHi}"/>
                      <TextBlock x:Name="ModelBadge1" Text="HALF VRAM" Style="{StaticResource KTextLabel}" Foreground="{DynamicResource ThemeInkMuted}" VerticalAlignment="Center" Margin="10,0,0,0"/>
                      <TextBlock x:Name="ModelSpec1" Text="2.2 GB VRAM  &#x00B7;  1.7x RT  &#x00B7;  2.4 GB HF" Style="{StaticResource KTextMeta}" Foreground="{DynamicResource ThemeInkMuted}" VerticalAlignment="Center" Margin="10,0,0,0"/>
                    </StackPanel>
                    <TextBlock x:Name="ModelDesc1" Text="Same Qwen neural voice at half the GPU memory for 8 GB cards." Style="{StaticResource KTextMeta}" Foreground="{DynamicResource ThemeInk}" Margin="0,4,0,0" TextTrimming="CharacterEllipsis"/>
                    <Grid x:Name="ModelProgRow1" Margin="0,6,0,0" Visibility="Collapsed">
                      <Grid.RowDefinitions><RowDefinition Height="Auto"/><RowDefinition Height="Auto"/></Grid.RowDefinitions>
                      <Border Grid.Row="0" Height="4" CornerRadius="2" Background="#24314A" ClipToBounds="True">
                        <Border x:Name="ModelProgFill1" HorizontalAlignment="Left" Width="12" Height="4" CornerRadius="2" Background="{DynamicResource ThemeAccent}"/>
                      </Border>
                      <TextBlock x:Name="ModelProgText1" Grid.Row="1" Text="Downloading..." Style="{StaticResource KTextMeta}" Foreground="{DynamicResource ThemeAccent}" Margin="0,3,0,0"/>
                    </Grid>
                  </StackPanel>
                  <StackPanel Grid.Column="1" Orientation="Horizontal" VerticalAlignment="Center">
                    <Button x:Name="ModelDelBtn1" Content="Remove" Style="{StaticResource KBtnGhost}" Padding="8,0" Margin="0,0,6,0" Visibility="Collapsed" ToolTip="Delete downloaded model files to free disk space"/>
                    <Button x:Name="ModelActBtn1" Content="DOWNLOAD" Style="{StaticResource KBtnGlass}" Height="32" MinWidth="104" Padding="14,0" ToolTip="Download from Hugging Face and switch live"/>
                  </StackPanel>
                </Grid>
              </Border>

              <!-- Model Card 2: LuxTTS Turbo -->
              <Border x:Name="ModelCard2" Style="{StaticResource KCard}" Padding="16,12" Margin="0,0,0,10"
                      Background="{DynamicResource ThemeGlass}" BorderBrush="{DynamicResource ThemeEdge}">
                <Grid>
                  <Grid.ColumnDefinitions>
                    <ColumnDefinition Width="*"/>
                    <ColumnDefinition Width="Auto"/>
                  </Grid.ColumnDefinitions>
                  <StackPanel Grid.Column="0" VerticalAlignment="Center" Margin="0,0,12,0">
                    <StackPanel Orientation="Horizontal" VerticalAlignment="Center">
                      <TextBlock x:Name="ModelName2" Text="LuxTTS Turbo" Style="{StaticResource KTextHeading}" FontSize="13" Foreground="{DynamicResource ThemeInkHi}"/>
                      <TextBlock x:Name="ModelBadge2" Text="ULTRA FAST" Style="{StaticResource KTextLabel}" Foreground="{DynamicResource ThemeOk}" VerticalAlignment="Center" Margin="10,0,0,0"/>
                      <TextBlock x:Name="ModelSpec2" Text="0.5 GB VRAM  &#x00B7;  6-9x RT  &#x00B7;  0.6 GB HF" Style="{StaticResource KTextMeta}" Foreground="{DynamicResource ThemeInkMuted}" VerticalAlignment="Center" Margin="10,0,0,0"/>
                    </StackPanel>
                    <TextBlock x:Name="ModelDesc2" Text="Instant 4-step Kafka (~300 ms, tiny VRAM, zero WoW stutter)." Style="{StaticResource KTextMeta}" Foreground="{DynamicResource ThemeInk}" Margin="0,4,0,0" TextTrimming="CharacterEllipsis"/>
                    <Grid x:Name="ModelProgRow2" Margin="0,6,0,0" Visibility="Collapsed">
                      <Grid.RowDefinitions><RowDefinition Height="Auto"/><RowDefinition Height="Auto"/></Grid.RowDefinitions>
                      <Border Grid.Row="0" Height="4" CornerRadius="2" Background="#24314A" ClipToBounds="True">
                        <Border x:Name="ModelProgFill2" HorizontalAlignment="Left" Width="12" Height="4" CornerRadius="2" Background="{DynamicResource ThemeAccent}"/>
                      </Border>
                      <TextBlock x:Name="ModelProgText2" Grid.Row="1" Text="Downloading..." Style="{StaticResource KTextMeta}" Foreground="{DynamicResource ThemeAccent}" Margin="0,3,0,0"/>
                    </Grid>
                  </StackPanel>
                  <StackPanel Grid.Column="1" Orientation="Horizontal" VerticalAlignment="Center">
                    <Button x:Name="ModelDelBtn2" Content="Remove" Style="{StaticResource KBtnGhost}" Padding="8,0" Margin="0,0,6,0" Visibility="Collapsed" ToolTip="Delete downloaded model files to free disk space"/>
                    <Button x:Name="ModelActBtn2" Content="DOWNLOAD" Style="{StaticResource KBtnGlass}" Height="32" MinWidth="104" Padding="14,0" ToolTip="Download from Hugging Face and switch live"/>
                  </StackPanel>
                </Grid>
              </Border>

              <!-- Voice stability (GET/POST /voice-settings: consistency) and memory (POST /unload, idle_unload_minutes).
                   The chip in use gets the raised fill and accent edge (Set-ChipRow). -->
              <Border x:Name="StabilityCard" Style="{StaticResource KCard}" Padding="16,12" Margin="0,0,0,10"
                      Background="{DynamicResource ThemeGlass}" BorderBrush="{DynamicResource ThemeEdge}">
                <StackPanel>
                  <Grid>
                    <TextBlock Text="VOICE STABILITY" Style="{StaticResource KTextLabel}" Foreground="{DynamicResource ThemeInkMuted}" VerticalAlignment="Center"/>
                    <TextBlock x:Name="StabilityNowText" Text="Checking..." Style="{StaticResource KTextMeta}" Foreground="{DynamicResource ThemeAccent}"
                               HorizontalAlignment="Right" VerticalAlignment="Center"/>
                  </Grid>
                  <StackPanel Orientation="Horizontal" Margin="0,8,0,0">
                    <Button x:Name="StabilitySteadyBtn" Content="Steady" Style="{StaticResource KBtnChip}" Margin="0,0,8,0"
                            ToolTip="The same line comes out the same way every time"/>
                    <Button x:Name="StabilityBalancedBtn" Content="Balanced" Style="{StaticResource KBtnChip}" Margin="0,0,8,0"
                            ToolTip="A little variety, still close to her reference clip (default)"/>
                    <Button x:Name="StabilityExpressiveBtn" Content="Expressive" Style="{StaticResource KBtnChip}"
                            ToolTip="More feeling and more variety from line to line"/>
                  </StackPanel>
                  <TextBlock x:Name="StabilityHintText" Text="Qwen models only. A change reloads the voice; Piper speaks until it is back."
                             Style="{StaticResource KTextMeta}" Foreground="{DynamicResource ThemeInkMuted}" TextWrapping="Wrap" Margin="0,6,0,0"/>

                  <Border Height="1" Background="{DynamicResource ThemeHairline}" Margin="0,12,0,12"/>

                  <Grid>
                    <TextBlock Text="MEMORY" Style="{StaticResource KTextLabel}" Foreground="{DynamicResource ThemeInkMuted}" VerticalAlignment="Center"/>
                    <TextBlock x:Name="MemoryNoteText" Text="Checking..." Style="{StaticResource KTextMeta}" Foreground="{DynamicResource ThemeAccent}"
                               HorizontalAlignment="Right" VerticalAlignment="Center"/>
                  </Grid>
                  <Grid Margin="0,8,0,0">
                    <Grid.ColumnDefinitions>
                      <ColumnDefinition Width="Auto"/>
                      <ColumnDefinition Width="*"/>
                    </Grid.ColumnDefinitions>
                    <Button x:Name="FreeVramBtn" Grid.Column="0" Content="FREE VRAM NOW" Style="{StaticResource KBtnGlass}" Height="28" Padding="12,0"
                            Foreground="{DynamicResource ThemeInkHi}" Background="{DynamicResource ThemeGlassRaised}" BorderBrush="{DynamicResource ThemeEdge}"
                            ToolTip="Unload the voice model now. The next line loads it again."/>
                    <StackPanel Grid.Column="1" Orientation="Horizontal" HorizontalAlignment="Right" VerticalAlignment="Center">
                      <TextBlock Text="Unload when idle" Style="{StaticResource KTextMeta}" Foreground="{DynamicResource ThemeInk}"
                                 VerticalAlignment="Center" Margin="0,0,8,0"/>
                      <Button x:Name="IdleOffBtn" Content="Never" Style="{StaticResource KBtnChip}" Margin="0,0,6,0" ToolTip="Keep the voice loaded"/>
                      <Button x:Name="Idle5Btn" Content="5 min" Style="{StaticResource KBtnChip}" Margin="0,0,6,0" ToolTip="Unload after 5 idle minutes"/>
                      <Button x:Name="Idle10Btn" Content="10 min" Style="{StaticResource KBtnChip}" Margin="0,0,6,0"
                              ToolTip="Unload after 10 idle minutes (good for a GPU model)"/>
                      <Button x:Name="Idle30Btn" Content="30 min" Style="{StaticResource KBtnChip}" ToolTip="Unload after 30 idle minutes"/>
                    </StackPanel>
                  </Grid>
                  <TextBlock Text="VRAM in use: LuxTTS about 0.5 GB, Qwen3-TTS 0.6B about 2.2 GB, Qwen3-TTS 1.7B about 4.2 GB. Piper and the bridge use none."
                             Style="{StaticResource KTextMeta}" Foreground="{DynamicResource ThemeInkMuted}" TextWrapping="Wrap" Margin="0,6,0,0"/>
                </StackPanel>
              </Border>

              <!-- Find more voices: this PC (GET /hardware), a Hugging Face search (GET /hf/search), and one download at a
                   time (POST /hf/download, GET /hf/status, POST /hf/cancel). Result rows are built by Show-HfResults. -->
              <Border x:Name="HfCard" Style="{StaticResource KCard}" Padding="16,12" Margin="0,0,0,10"
                      Background="{DynamicResource ThemeGlass}" BorderBrush="{DynamicResource ThemeEdge}">
                <StackPanel>
                  <Grid>
                    <TextBlock Text="Find more voices" Style="{StaticResource KTextHeading}" FontSize="13" Foreground="{DynamicResource ThemeInkHi}"
                               VerticalAlignment="Center"/>
                    <TextBlock Text="HUGGING FACE" Style="{StaticResource KTextLabel}" Foreground="{DynamicResource ThemeInkMuted}"
                               HorizontalAlignment="Right" VerticalAlignment="Center"/>
                  </Grid>
                  <TextBlock x:Name="HfHardwareText" Text="This PC: checking..." Style="{StaticResource KTextMeta}" Foreground="{DynamicResource ThemeInk}"
                             Margin="0,4,0,0" TextTrimming="CharacterEllipsis"/>
                  <Grid Margin="0,10,0,0">
                    <Grid.ColumnDefinitions>
                      <ColumnDefinition Width="*"/>
                      <ColumnDefinition Width="Auto"/>
                    </Grid.ColumnDefinitions>
                    <TextBox x:Name="HfSearchBox" Grid.Column="0" Style="{StaticResource KInput}"
                             Background="{DynamicResource ThemeWell}" Foreground="{DynamicResource ThemeInkHi}"
                             BorderBrush="{DynamicResource ThemeHairline}" CaretBrush="{DynamicResource ThemeAccent}"
                             ToolTip="Search text-to-speech models. Leave it empty for the most downloaded. Press Enter to search."/>
                    <Button x:Name="HfSearchBtn" Grid.Column="1" Content="SEARCH" Style="{StaticResource KBtnGlass}" MinWidth="104" Padding="14,0" Margin="8,0,0,0"
                            Foreground="{DynamicResource ThemeInkHi}" Background="{DynamicResource ThemeGlassRaised}" BorderBrush="{DynamicResource ThemeEdge}"
                            ToolTip="Search Hugging Face and check each model against this PC"/>
                  </Grid>
                  <CheckBox x:Name="HfShowAllCheck" Style="{StaticResource KCheck}" Content="Also show models Kafka cannot use" Margin="0,8,0,0"
                            ToolTip="Models without voice cloning can be downloaded, but Kafka cannot speak with them"/>
                  <Grid x:Name="HfProgRow" Margin="0,10,0,0" Visibility="Collapsed">
                    <Grid.ColumnDefinitions>
                      <ColumnDefinition Width="*"/>
                      <ColumnDefinition Width="Auto"/>
                    </Grid.ColumnDefinitions>
                    <Grid.RowDefinitions><RowDefinition Height="Auto"/><RowDefinition Height="Auto"/></Grid.RowDefinitions>
                    <Border x:Name="HfProgTrack" Grid.Row="0" Height="4" CornerRadius="2" Background="#24314A" ClipToBounds="True" VerticalAlignment="Center">
                      <Border x:Name="HfProgFill" HorizontalAlignment="Left" Width="8" Height="4" CornerRadius="2" Background="{DynamicResource ThemeAccent}"/>
                    </Border>
                    <TextBlock x:Name="HfProgText" Grid.Row="1" Text="Downloading..." Style="{StaticResource KTextMeta}" Foreground="{DynamicResource ThemeAccent}"
                               Margin="0,3,0,0" TextTrimming="CharacterEllipsis"/>
                    <Button x:Name="HfCancelBtn" Grid.Column="1" Grid.RowSpan="2" Content="Cancel" Style="{StaticResource KBtnGhost}" Margin="8,0,-12,0"
                            Foreground="{DynamicResource ThemeInk}" ToolTip="Stop this download"/>
                  </Grid>
                  <TextBlock x:Name="HfStatusText" Text="Search to see which models run well on this PC." Style="{StaticResource KTextMeta}"
                             Foreground="{DynamicResource ThemeInkMuted}" TextWrapping="Wrap" Margin="0,10,0,0"/>
                  <StackPanel x:Name="HfResultsList" Margin="0,8,0,0"/>
                  <TextBlock Text="Kafka speaks with Qwen3-TTS Base and LuxTTS models: they clone her from refs\kafka_ref_clean.wav, so they can say Use. Other models need a new server backend first, so they are Download only."
                             Style="{StaticResource KTextMeta}" Foreground="{DynamicResource ThemeInkMuted}" TextWrapping="Wrap" LineHeight="16" Margin="0,4,0,0"/>
                </StackPanel>
              </Border>

              <!-- Reference & offload note -->
              <Border Style="{StaticResource KCard}" Padding="16,12"
                      Background="{DynamicResource ThemeGlass}" BorderBrush="{DynamicResource ThemeHairline}">
                <TextBlock Text="Qwen3-TTS clones Kafka from the bundled clip (refs\kafka_ref_clean.wav), LuxTTS from its first 4.75 s (refs\kafka_ref_short.wav). Only one model is loaded in VRAM at a time."
                           Style="{StaticResource KTextMeta}" Foreground="{DynamicResource ThemeInkMuted}" TextWrapping="Wrap" LineHeight="16"/>
              </Border>
             </StackPanel>
            </ScrollViewer>
          </Grid>

          <!-- ROW 4: what WoW last did, the composer's keys, and the project link -->
          <Grid Grid.Row="4" Margin="0,12,0,0">
            <StackPanel Orientation="Horizontal" HorizontalAlignment="Left">
              <TextBlock x:Name="MetaWow" Text="WoW: waiting" Style="{StaticResource KTextMeta}" Foreground="{DynamicResource ThemeInkMuted}" Margin="0,0,12,0"/>
              <TextBlock x:Name="MetaLast" Text="Last: none yet" Style="{StaticResource KTextMeta}" Foreground="{DynamicResource ThemeInkMuted}"/>
            </StackPanel>
            <StackPanel Orientation="Horizontal" HorizontalAlignment="Right">
              <TextBlock Text="Up: history   Esc: stop" Style="{StaticResource KTextMeta}" Foreground="{DynamicResource ThemeInkMuted}" Margin="0,0,16,0"/>
              <TextBlock x:Name="FooterGh" Text="T-J-X/True-Kafka-TTS" Style="{StaticResource KTextMeta}" Foreground="{DynamicResource ThemeAccent}"
                         Cursor="Hand" ToolTip="Open github.com/T-J-X/True-Kafka-TTS"/>
            </StackPanel>
          </Grid>
        </Grid>

        <!-- ====================================================================== -->
        <!-- LAYER 4: SIGNATURE BOTTOM-RIGHT FLOATING BY TJX LOCKUP (NO SLAB)       -->
        <!-- Consistent across Helper, Installer, Downloader, and Web Setup Guide!  -->
        <!-- ====================================================================== -->
        <Border x:Name="TjxBadge" HorizontalAlignment="Right" VerticalAlignment="Bottom" Margin="0,0,22,16"
                Background="Transparent" BorderBrush="Transparent" BorderThickness="0" Padding="4,2"
                Cursor="Hand" ToolTip="Open https://github.com/T-J-X/True-Kafka-TTS">
          <StackPanel Orientation="Horizontal" VerticalAlignment="Center">
            <TextBlock Text="BY" Foreground="#FFFFFF" FontFamily="{StaticResource DisplayFont}" FontSize="20" FontWeight="Black" FontStyle="Italic"
                       VerticalAlignment="Center" Margin="0,0,10,0" RenderTransformOrigin="0.5,0.5">
              <TextBlock.RenderTransform><SkewTransform AngleX="-10"/></TextBlock.RenderTransform>
              <TextBlock.Effect>
                <DropShadowEffect Color="#000000" BlurRadius="14" ShadowDepth="2" Direction="270" Opacity="0.92"/>
              </TextBlock.Effect>
            </TextBlock>
            <Grid Width="134" Height="54" ClipToBounds="False">
              <Image x:Name="LogoCyan" Width="134" Height="54" Stretch="Uniform" Opacity="0">
                <Image.RenderTransform>
                  <TransformGroup>
                    <SkewTransform x:Name="LogoCyanSkew" AngleX="0"/>
                    <TranslateTransform x:Name="LogoCyanTx" X="0" Y="0"/>
                  </TransformGroup>
                </Image.RenderTransform>
              </Image>
              <Image x:Name="LogoMag" Width="134" Height="54" Stretch="Uniform" Opacity="0">
                <Image.RenderTransform>
                  <TransformGroup>
                    <SkewTransform x:Name="LogoMagSkew" AngleX="0"/>
                    <TranslateTransform x:Name="LogoMagTx" X="0" Y="0"/>
                  </TransformGroup>
                </Image.RenderTransform>
              </Image>
              <Image x:Name="LogoBase" Width="134" Height="54" Stretch="Uniform">
                <Image.Effect>
                  <DropShadowEffect x:Name="LogoHalo" Color="#7C6BFF" BlurRadius="16" ShadowDepth="0" Opacity="0.72"/>
                </Image.Effect>
                <Image.RenderTransform>
                  <TransformGroup>
                    <SkewTransform x:Name="LogoBaseSkew" AngleX="0"/>
                    <TranslateTransform x:Name="LogoBaseTx" X="0" Y="0"/>
                  </TransformGroup>
                </Image.RenderTransform>
              </Image>
              <Image x:Name="LogoTear" Width="134" Height="54" Stretch="Uniform" Opacity="0">
                <Image.RenderTransform>
                  <TranslateTransform x:Name="LogoTearTx" X="0" Y="0"/>
                </Image.RenderTransform>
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
# The installer shows the walk ('install'); the downloader the balcony ('download', the app's install_alt1),
# anchored right so she stands beside the card.
$script:HeroSpec = @{
    'download'      = @{ Art = 'kafka_hero_lace_balcony.jpg'; Focus = '0.77,0.20'; Rings = '1565 540 220 38 -8 16 1 0.30 4.0; 1540 350 215 37 -10 20 -1 0.24 3.4' }
    'install'       = @{ Art = 'kafka_hero_lace_walk.jpg';    Focus = '0.70,0.15'; Rings = '1365 440 340 56 3 14 1 0.32 4.4; 1360 300 210 37 5 18 -1 0.26 3.6; 1478 292 38 11 -20 9 -1 0.45 2.6' }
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

function Remove-HeroSpin($Target) {
    # Takes a screen's endless animation off for good (a progress fill that has settled): stopped now, not begun again
    if ($null -eq $Target) { return }
    foreach ($spin in @($script:heroSpins)) {
        if ([object]::ReferenceEquals($spin[0], $Target)) {
            [void]$script:heroSpins.Remove($spin)
            try { $Target.BeginAnimation($spin[1], $null) } catch { }
        }
    }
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
if ($PreviewVoice -ge 0) { $script:heroVoice = $PreviewVoice }
Show-Hero 'studio'
$avBmp = Load-Bitmap (Join-Path $Assets 'kafka_avatar.png')
if ($avBmp) { (Find-El 'AvatarImg').Source = $avBmp }

$taskbarIcons = @{
    green = Load-Bitmap (Join-Path $Assets 'kafka_ring_green.png')
    amber = Load-Bitmap (Join-Path $Assets 'kafka_ring_amber.png')
    red   = Load-Bitmap (Join-Path $Assets 'kafka_ring_red.png')
    app   = Load-Bitmap (Join-Path $Assets 'kafka_app.ico')
}
if ($taskbarIcons.app) { $window.Icon = $taskbarIcons.app } elseif ($taskbarIcons.green) { $window.Icon = $taskbarIcons.green }

$logoBmp     = Load-Bitmap (Join-Path $Assets 'tjx_logo.png')
$logoCyanBmp = Load-Bitmap (Join-Path $Assets 'tjx_logo_cyan.png')
$logoMagBmp  = Load-Bitmap (Join-Path $Assets 'tjx_logo_mag.png')
if ($logoBmp) {
    (Find-El 'LogoBase').Source = $logoBmp
    (Find-El 'LogoTear').Source = $logoBmp
    (Find-El 'LogoCyan').Source = if ($logoCyanBmp) { $logoCyanBmp } else { $logoBmp }
    (Find-El 'LogoMag').Source  = if ($logoMagBmp)  { $logoMagBmp }  else { $logoBmp }
}

$eqBars = @(0..10 | ForEach-Object { Find-El "EqBar$_" })
$bc = New-Object Windows.Media.BrushConverter
function Brush([string]$hex) { return $bc.ConvertFromString($hex) }
function Col([string]$hex) { return [Windows.Media.ColorConverter]::ConvertFromString($hex) }

function Make-GradBrush([string]$c0, [string]$c1, [string]$c2, [double]$x0 = 0, [double]$y0 = 0, [double]$x1 = 1, [double]$y1 = 1) {
    $lg = New-Object Windows.Media.LinearGradientBrush
    $lg.StartPoint = New-Object Windows.Point($x0, $y0)
    $lg.EndPoint   = New-Object Windows.Point($x1, $y1)
    [void]$lg.GradientStops.Add((New-Object Windows.Media.GradientStop((Col $c0), 0.0)))
    [void]$lg.GradientStops.Add((New-Object Windows.Media.GradientStop((Col $c1), 0.52)))
    [void]$lg.GradientStops.Add((New-Object Windows.Media.GradientStop((Col $c2), 1.0)))
    return $lg
}

# ---- Theme brushes ----
# The column's colours are the window's Theme* brushes (see the XAML). Set-ThemeBrush points one colour of an
# element at one of them by name, which is what DynamicResource does in the XAML.
#   $what: Ink = text colour, Fill = background, Edge = border, Stroke / Dot = outline / fill of a shape.
function Set-ThemeBrush($el, [string]$what, [string]$key) {
    try {
        $prop = $null
        if ($what -eq 'Ink') {
            $prop = if ($el -is [Windows.Controls.TextBlock]) { [Windows.Controls.TextBlock]::ForegroundProperty } else { [Windows.Controls.Control]::ForegroundProperty }
        } elseif ($what -eq 'Fill') {
            $prop = if ($el -is [Windows.Controls.Border]) { [Windows.Controls.Border]::BackgroundProperty } else { [Windows.Controls.Control]::BackgroundProperty }
        } elseif ($what -eq 'Edge') {
            $prop = if ($el -is [Windows.Controls.Border]) { [Windows.Controls.Border]::BorderBrushProperty } else { [Windows.Controls.Control]::BorderBrushProperty }
        } elseif ($what -eq 'Stroke') {
            $prop = [Windows.Shapes.Shape]::StrokeProperty
        } elseif ($what -eq 'Dot') {
            $prop = [Windows.Shapes.Shape]::FillProperty
        }
        if ($null -ne $el -and $null -ne $prop) { $el.SetResourceReference($prop, $key) }
    } catch { }
}

(Find-El 'PlayerEditBox').Text = $script:playerName
(Find-El 'WowPickStepText').Text = "Type /sp in WoW chat and select '$VoiceName'. It is also under Esc > Options > Accessibility > TTS."
(Find-El 'WowVoiceBadge').Text = $VoiceName
(Find-El 'SpeakFeedback').Text = "Ready through '$VoiceName'"
$arrow = [char]0x2192
(Find-El 'PipelineText').Text = "Spoken Players $arrow 64-bit SAPI 5 $arrow signed kafka_sapi.dll $arrow 127.0.0.1:$Port (Qwen / Piper)"

# ---- Smooth 60 FPS GPU-Accelerated Orbital Ring Animations ----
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

# ---- Composer focus: the capsule's hairline takes the accent colour while its text box has the keyboard ----
(Find-El 'SpeakInput').Add_GotKeyboardFocus({ Set-ThemeBrush (Find-El 'ComposerShell') 'Edge' 'ThemeAccent' })
(Find-El 'SpeakInput').Add_LostKeyboardFocus({ Set-ThemeBrush (Find-El 'ComposerShell') 'Edge' 'ThemeHairline' })

# ---- Per-Tab Kafka (Voice, WoW, Health, Models): each tab has its own picture; Show-Hero cross-fades them ----
$script:tabHero = @('studio', 'studio_wow', 'studio_health', 'studio_models')
function Set-TabBackdrop([int]$idx) {
    if ($idx -ge 0 -and $idx -lt $script:tabHero.Count) { Show-Hero $script:tabHero[$idx] }
}

# ---- Smooth Ease-Out Segmented Navigation ----
$script:tabs = @(
    @{ Btn = (Find-El 'TabVoiceBtn');  Panel = (Find-El 'PanelVoice') },
    @{ Btn = (Find-El 'TabWowBtn');    Panel = (Find-El 'PanelWow') },
    @{ Btn = (Find-El 'TabToolsBtn');  Panel = (Find-El 'PanelTools') },
    @{ Btn = (Find-El 'TabModelsBtn'); Panel = (Find-El 'PanelModels') }
)
$script:activeTabIdx = -1

function Start-ViewEntrance([Windows.UIElement]$el) {
    try {
        $ease = New-Object Windows.Media.Animation.CubicEase
        $ease.EasingMode = [Windows.Media.Animation.EasingMode]::EaseOut
        $fade = New-Object Windows.Media.Animation.DoubleAnimation(0.0, 1.0, [TimeSpan]::FromMilliseconds(185))
        $fade.EasingFunction = $ease
        $el.BeginAnimation([Windows.UIElement]::OpacityProperty, $fade)

        $slide = New-Object Windows.Media.Animation.DoubleAnimation(7.0, 0.0, [TimeSpan]::FromMilliseconds(200))
        $slide.EasingFunction = $ease
        (Find-El 'WorkspaceSlide').BeginAnimation([Windows.Media.TranslateTransform]::YProperty, $slide)
    } catch { }
}

function Select-HelperTab([int]$idx) {
    if ($idx -eq $script:activeTabIdx) { return }
    $script:activeTabIdx = $idx
    for ($i = 0; $i -lt $script:tabs.Count; $i++) {
        $active = ($i -eq $idx)
        $script:tabs[$i].Panel.Visibility = if ($active) { 'Visible' } else { 'Collapsed' }
        # The open tab is a raised glass pill with bright text; the others are bare, muted words.
        $tabBtn = $script:tabs[$i].Btn
        if ($active) {
            Set-ThemeBrush $tabBtn 'Fill' 'ThemeGlassRaised'
            Set-ThemeBrush $tabBtn 'Edge' 'ThemeEdge'
            Set-ThemeBrush $tabBtn 'Ink'  'ThemeInkHi'
        } else {
            $tabBtn.Background  = [Windows.Media.Brushes]::Transparent
            $tabBtn.BorderBrush = [Windows.Media.Brushes]::Transparent
            Set-ThemeBrush $tabBtn 'Ink' 'ThemeInkMuted'
        }
    }
    Start-ViewEntrance $script:tabs[$idx].Panel
    Set-TabBackdrop $idx
    if ($idx -eq 0) { (Find-El 'SpeakInput').Focus() | Out-Null }
    if ($idx -eq 3) { Update-ModelsPanel }
}
(Find-El 'TabVoiceBtn').Add_Click({ Select-HelperTab 0 })
(Find-El 'TabWowBtn').Add_Click({ Select-HelperTab 1 })
(Find-El 'TabToolsBtn').Add_Click({ Select-HelperTab 2 })
(Find-El 'TabModelsBtn').Add_Click({ Select-HelperTab 3 })

# ---- Fast Loopback Health Probe ----
function Get-LiveHealth {
    if ($PreviewState -eq 'green') {
        return [pscustomobject]@{ state = 'ready'; backend = 'faster-qwen3-tts'; speed = 1.7; voice = 'qwen'; lines = 18; cache_hits = 5; lines_by_voice = [pscustomobject]@{ qwen = 18; piper = 1 } }
    }
    if ($PreviewState -eq 'amber') {
        return [pscustomobject]@{ state = 'loading'; voice = 'piper'; loading_s = 12; last_load_s = 28; lines = 2; lines_by_voice = [pscustomobject]@{ qwen = 0; piper = 2 } }
    }
    if ($PreviewState -eq 'red') { return $null }
    try {
        $req = [Net.WebRequest]::Create("http://127.0.0.1:$Port/health")
        $req.Timeout = 450
        $req.ReadWriteTimeout = 450
        $resp = $req.GetResponse()
        try {
            $sr = New-Object IO.StreamReader($resp.GetResponseStream())
            $json = $sr.ReadToEnd()
            $sr.Close()
            return ($json | ConvertFrom-Json)
        } finally {
            $resp.Close()
        }
    } catch { return $null }
}

function Format-EtaText($health) {
    if ($null -eq $health) { return 'a few minutes' }
    $loadingS = $null; $lastLoadS = $null
    if ($health.PSObject.Properties['loading_s'] -and $null -ne $health.loading_s) { $loadingS = [double]$health.loading_s }
    if ($health.PSObject.Properties['last_load_s'] -and $null -ne $health.last_load_s) { $lastLoadS = [double]$health.last_load_s }
    if ($null -ne $lastLoadS -and $null -ne $loadingS) {
        $left = [Math]::Max(0.0, $lastLoadS - $loadingS)
        if ($left -lt 45) { return 'less than a minute' }
        $mins = [Math]::Max(1, [int][Math]::Round($left / 60.0))
        if ($mins -eq 1) { return 'about 1 minute' }
        return "about $mins minutes"
    }
    if ($null -ne $loadingS -and $loadingS -ge 120) { return 'just a few more minutes' }
    return 'a few minutes'
}

function Format-GreetingLine($health) {
    $who = if ($script:playerName) { $script:playerName } else { 'there' }
    if ($null -eq $health) {
        return "Hi $who, the TTS server is not running yet. Click Start above or wait a moment for it to warm up."
    }
    $st = "$($health.state)"
    if ($st -eq 'ready') {
        return "Hi $who, I've been waiting for you. This is the real Kafka using a bridge and not Piper, ready to use with World of Warcraft."
    }
    if ($st -eq 'loading') {
        $eta = Format-EtaText $health
        return "Hi $who, take your time, relax, and the TTS server will be on in $eta."
    }
    if ($st -eq 'idle') {
        return "Hi $who, my voice model is resting so your graphics card has its memory back. The next line wakes it; Piper says that one."
    }
    $err = if ($health.PSObject.Properties['error'] -and $health.error) { "$($health.error)" } else { 'warming up' }
    if ($err -match 'starting it again in (\d+)\s*s') {
        $mins = [Math]::Max(1, [int][Math]::Ceiling([int]$Matches[1] / 60.0))
        $unit = if ($mins -eq 1) { 'minute' } else { 'minutes' }
        return "Hi $who, take your time, relax, and the TTS server will be on in about $mins $unit."
    }
    return "Hi $who, the TTS server is not running yet. It needs attention ($err)."
}

function Read-BridgeSummary {
    $out = @{ Last = 'Last: none yet'; Wow = 'WoW: waiting' }
    $logFile = Join-Path $LogDir 'bridge.log'
    if (-not (Test-Path -LiteralPath $logFile)) { return $out }
    try {
        $lines = @(Get-Content -LiteralPath $logFile -Tail 80 -ErrorAction Stop)
        for ($i = $lines.Count - 1; $i -ge 0; $i--) {
            $ln = $lines[$i]
            if ($out.Last -eq 'Last: none yet' -and $ln -match '^(\d\d:\d\d):\d\dZ.*said\s+"([^"]*)"') {
                $t = $Matches[1]
                $who = if ($ln -match 'fallback voice') { 'Backup' } else { 'Kafka' }
                $out.Last = "Last: $who ($t)"
            }
            if ($out.Wow -eq 'WoW: waiting' -and $ln -match 'loaded into .*Wow.*\.exe') {
                $out.Wow = 'WoW: voice loaded'
            }
        }
    } catch { }
    return $out
}

# ---- The glass: dark only ----
# The lens behind the left column fades from dense smoked glass into Kafka's art.
function Apply-GlassTheme {
    try {
        $scrim = New-Object Windows.Media.LinearGradientBrush
        $scrim.StartPoint = New-Object Windows.Point(0, 0.5); $scrim.EndPoint = New-Object Windows.Point(1, 0.5)
        [void]$scrim.GradientStops.Add((New-Object Windows.Media.GradientStop((Col '#C40A1022'), 0.00)))
        [void]$scrim.GradientStops.Add((New-Object Windows.Media.GradientStop((Col '#AC0E162E'), 0.46)))
        [void]$scrim.GradientStops.Add((New-Object Windows.Media.GradientStop((Col '#58121B36'), 0.56)))
        [void]$scrim.GradientStops.Add((New-Object Windows.Media.GradientStop((Col '#000C111D'), 0.65)))
        (Find-El 'LeftScrim').Fill = $scrim
    } catch {
        # Cosmetic only: the window still opens. Screenshot runs report it so a broken lens cannot pass unseen.
        if ($env:KAFKA_UI_SHOT) { [Console]::Out.WriteLine("ui-warn: glass: $($_.Exception.Message) (line $($_.InvocationInfo.ScriptLineNumber))") }
    }
}

# ---- Apply State Palette to the Glowing Blue/Purple (or Amber / Red) Rings ----
function Set-RingStateTheme([string]$colour) {
    if ($colour -eq 'green') {
        # Radiant Electric Blue + Neon Purple glow around Kafka!
        $outerB = Make-GradBrush '#3EE6FF' '#6C7CFF' '#B44CFF' 0 0 1 1
        $innerB = Make-GradBrush '#C084FC' '#3EE6FF' '#E03B9D' 1 0 0 1
        $glow1  = '#3EE6FF'
        $glow2  = '#A855F7'
    } elseif ($colour -eq 'amber') {
        $outerB = Make-GradBrush '#FFD166' '#F5B726' '#D97706' 0 0 1 1
        $innerB = Make-GradBrush '#F59E0B' '#FFE08A' '#C2663F' 1 0 0 1
        $glow1  = '#F5B726'
        $glow2  = '#FF9F1C'
    } else {
        $outerB = Make-GradBrush '#FF4265' '#E11D48' '#9F1239' 0 0 1 1
        $innerB = Make-GradBrush '#FF6B86' '#FF4265' '#C82E86' 1 0 0 1
        $glow1  = '#FF4265'
        $glow2  = '#E11D48'
    }
    (Find-El 'AvRingOuter').Stroke    = $outerB
    (Find-El 'AvRingInner').Stroke    = $innerB
    (Find-El 'AvatarGlow').Color      = Col $glow1
    (Find-El 'AvatarGlowInner').Color = Col $glow2
    # Kafka's threads take the state's colour too
    Set-HeroTint $(if ($colour -eq 'green' -or $colour -eq 'amber') { $colour } else { 'red' })
    # The state dot's own colour is set with the status words in Update-LiveStatus; only its glow is the ring's.
    (Find-El 'StateDotGlow').Color    = Col $glow1
    # Update Windows taskbar & Alt+Tab icon dynamically to match Kafka's live ring colour!
    if ($taskbarIcons[$colour]) { $window.Icon = $taskbarIcons[$colour] }
}

# ---- Detect World of Warcraft & Spoken Players Addon Automatically ----
function Find-WowSpokenPlayers {
    $wowRoots = New-Object System.Collections.Generic.List[string]
    foreach ($rk in @(
        'HKLM:\SOFTWARE\WOW6432Node\Blizzard Entertainment\World of Warcraft',
        'HKLM:\SOFTWARE\Blizzard Entertainment\World of Warcraft'
    )) {
        try {
            $p = Get-RegValue $rk 'InstallPath'
            if ($p -and (Test-Path -LiteralPath $p)) {
                $norm = ("$p").TrimEnd('\')
                # InstallPath often ends in \_retail_\; walk up to the main WoW folder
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

    $foundFlavors = New-Object System.Collections.Generic.List[string]
    $addonFlavors = New-Object System.Collections.Generic.List[string]
    foreach ($root in $wowRoots) {
        foreach ($flav in @('_retail_', '_forever_', '_classic_', '_classic_era_', '_cata_', '_anniversary_', '_ptr_')) {
            $fDir = Join-Path $root $flav
            if (-not (Test-Path -LiteralPath $fDir)) { continue }
            $label = $flav.Trim('_')
            if (-not $foundFlavors.Contains($label)) { [void]$foundFlavors.Add($label) }
            $addonsDir = Join-Path $fDir 'Interface\AddOns'
            if (Test-Path -LiteralPath $addonsDir) {
                $hit = Get-ChildItem -LiteralPath $addonsDir -Directory -ErrorAction SilentlyContinue | Where-Object {
                    $_.Name -match 'Spoken.*Player|SpokenPlayers'
                } | Select-Object -First 1
                if ($hit -and (-not $addonFlavors.Contains($label))) { [void]$addonFlavors.Add($label) }
            }
        }
    }
    return [pscustomobject]@{
        WowFound     = ($foundFlavors.Count -gt 0)
        WowFlavors   = @($foundFlavors)
        AddonFound   = ($addonFlavors.Count -gt 0)
        AddonFlavors = @($addonFlavors)
    }
}

# Step 01 of the WoW tab says what was found on this PC. The badge is a word in a state colour (green: done,
# amber: something to do, muted: nothing found); the WoW versions found go in the sentence, where there is room.
function Update-WowAddonDetection {
    $info = Find-WowSpokenPlayers
    $badge = Find-El 'AddonStatusBadge'
    $title = Find-El 'AddonStepTitle'
    $desc  = Find-El 'AddonStepDesc'
    $btn   = Find-El 'CurseBtn'

    if ($info.AddonFound) {
        $fl = ($info.AddonFlavors -join ', ')
        $badge.Text = 'INSTALLED'
        Set-ThemeBrush $badge 'Ink' 'ThemeOk'
        $title.Text = 'Addon ready'
        $desc.Text  = "Spoken Players is installed ($fl). Restart WoW, then pick Kafka in /sp. After you install or update the Voicepack, re-run Koaxia TTS once."
        $btn.Content = 'ADDON PAGE'
    } elseif ($info.WowFound) {
        $fl = ($info.WowFlavors -join ', ')
        $badge.Text = 'WOW FOUND'
        Set-ThemeBrush $badge 'Ink' 'ThemeWarn'
        $title.Text = 'Install the addon'
        $desc.Text  = "WoW ($fl) is here, but Spoken Players is not in Interface\AddOns yet. Install it from CurseForge (Voicepack first if you use it), then restart WoW."
        $btn.Content = 'INSTALL ADDON'
    } else {
        $badge.Text = 'ADDON NEEDED'
        Set-ThemeBrush $badge 'Ink' 'ThemeInkMuted'
        $title.Text = 'Install the addon'
        $desc.Text  = "Install Spoken Players - Chat TTS from CurseForge. Already have it? Go to step 02, and re-run Koaxia TTS after you install or update the Voicepack."
        $btn.Content = 'CURSEFORGE'
    }
}

# ---- Live 6-Point PC SAPI & Authenticode Health Scanner ----
# One row of the list: a 16px glyph (a green tick, or a red exclamation mark) and the sentence beside it.
# The glyph's shape carries the result, so it does not depend on telling the two colours apart.
$script:checkTick = 'M3.5,8.5 L6.5,11.5 L12.5,4.5'
$script:checkWarn = 'M8,3.5 L8,9 M8,12.3 L8,12.7'
function Set-CheckBadge([int]$idx, [bool]$ok, [string]$label) {
    $mark = Find-El "ChkMark$idx"
    $txt  = Find-El "ChkText$idx"
    $txt.Text = $label
    try {
        if ($ok) {
            $mark.Data = [Windows.Media.Geometry]::Parse($script:checkTick)
            Set-ThemeBrush $mark 'Stroke' 'ThemeOk'
            $mark.ToolTip = 'Passed'
        } else {
            $mark.Data = [Windows.Media.Geometry]::Parse($script:checkWarn)
            Set-ThemeBrush $mark 'Stroke' 'ThemeBad'
            $mark.ToolTip = 'Failed: run Kafka Doctor'
        }
    } catch { }
}

function Update-PcHealthChecks {
    $passed = 0
    $tokPath = Join-Path $VoicesTokens $TokenKey
    $c0 = Test-Path -LiteralPath $tokPath
    Set-CheckBadge 0 $c0 '64-bit SAPI registered (WoW)'
    if ($c0) { $passed++ }

    $dllPath = Join-Path $AppRoot 'kafka_sapi.dll'
    if (-not (Test-Path -LiteralPath $dllPath)) { $dllPath = Join-Path $InstalledRoot 'kafka_sapi.dll' }
    $c1 = Test-Path -LiteralPath $dllPath
    Set-CheckBadge 1 $c1 'Rust COM engine (kafka_sapi.dll)'
    if ($c1) { $passed++ }

    $c2 = $false; $c3 = $false
    if ($c1) {
        try {
            $sig = Get-AuthenticodeSignature -LiteralPath $dllPath
            $c2 = ($sig.Status -eq 'Valid')
            $c3 = ($sig.Status -eq 'Valid' -and $null -ne $sig.SignerCertificate)
        } catch { }
    }
    Set-CheckBadge 2 $c2 'Authenticode signature valid'
    Set-CheckBadge 3 $c3 'Per-PC signing cert trusted'
    if ($c2) { $passed++ }
    if ($c3) { $passed++ }

    $c4 = $false
    try {
        $sp = New-Object -ComObject SAPI.SpVoice
        $c4 = (@($sp.GetVoices() | Where-Object { $_.GetDescription() -eq $VoiceName }).Count -gt 0)
    } catch { }
    Set-CheckBadge 4 $c4 "Windows lists '$VoiceName'"
    if ($c4) { $passed++ }

    $c5 = -not (Test-Path -LiteralPath 'HKLM:\SOFTWARE\Wine')
    Set-CheckBadge 5 $c5 'WoW allowed to list voices'
    if ($c5) { $passed++ }

    $sum = Find-El 'HealthSummaryText'
    if ($passed -eq 6) {
        $sum.Text = 'All 6 checks passed'
        Set-ThemeBrush $sum 'Ink' 'ThemeOk'
    } else {
        $sum.Text = "$passed of 6 checks passed. Run Kafka Doctor."
        Set-ThemeBrush $sum 'Ink' 'ThemeWarn'
    }
}

$script:lastHealth = $null
$script:currentColour = 'grey'
function Update-LiveStatus {
    $h = Get-LiveHealth
    $script:lastHealth = $h
    $colour = 'red'
    $stateLine = "Server offline (port $Port)"
    $stateKey = 'ThemeBad'
    $qwenLines = '0'
    $piperLines = '0'
    $dot = [char]0x00B7

    if ($null -ne $h) {
        $st = "$($h.state)"
        if ($h.PSObject.Properties['lines_by_voice'] -and $null -ne $h.lines_by_voice) {
            if ($h.lines_by_voice.PSObject.Properties['qwen'])  { $qwenLines  = "$($h.lines_by_voice.qwen)" }
            if ($h.lines_by_voice.PSObject.Properties['piper']) { $piperLines = "$($h.lines_by_voice.piper)" }
        } elseif ($h.PSObject.Properties['lines'] -and $null -ne $h.lines) {
            $qwenLines = "$($h.lines)"
        }
        $spdTxt = if ($h.PSObject.Properties['speed'] -and $h.speed) { "  $dot  $([Math]::Round([double]$h.speed, 1))x realtime" } else { '' }
        $activeModelName = if ($h.PSObject.Properties['model_name'] -and $h.model_name) { "$($h.model_name)" } else { 'Qwen3-TTS 1.7B' }
        $dlModel = if ($h.PSObject.Properties['downloading_model']) { $h.downloading_model } else { $null }

        if ($st -eq 'ready') {
            $colour = 'green'
            $stateLine = "$activeModelName Ready$spdTxt"
            if ($null -ne $dlModel) { $stateLine += "  $dot  DL $($dlModel.name) $($dlModel.pct)%" }
            $stateKey = 'ThemeAccent'
        } elseif ($st -eq 'loading') {
            $colour = 'amber'
            $eta = Format-EtaText $h
            $stateLine = "Piper Backup Active  $dot  Loading $activeModelName ($eta)"
            $stateKey = 'ThemeWarn'
        } elseif ($st -eq 'idle') {
            # Free VRAM now, or the idle time passed: the model's process has ended, so its VRAM and
            # RAM are back. The next line starts it again and Piper says that one.
            $colour = 'amber'
            $stateLine = "$activeModelName Resting  $dot  VRAM free, the next line wakes it"
            $stateKey = 'ThemeWarn'
        } elseif ("$($h.voice)" -eq 'piper') {
            $colour = 'amber'
            $stateLine = 'Kafka Piper CPU Backup Active'
            $stateKey = 'ThemeWarn'
        } else {
            $colour = 'red'
            $errMsg = if ($h.PSObject.Properties['error'] -and $h.error) { "$($h.error)" } else { 'Server error' }
            $stateLine = "Server issue: $errMsg"
        }
    }

    if ($colour -ne $script:currentColour) {
        $script:currentColour = $colour
        Set-RingStateTheme $colour
    }

    # The status words and their dot share one state colour: accent = ready, amber = backup voice, red = offline.
    (Find-El 'StateLineText').Text   = $stateLine
    Set-ThemeBrush (Find-El 'StateLineText') 'Ink' $stateKey
    Set-ThemeBrush (Find-El 'StateDot') 'Dot' $stateKey
    $cacheHits = 0
    if ($null -ne $h -and $h.PSObject.Properties['cache_hits'] -and $null -ne $h.cache_hits) {
        $cacheHits = [int]$h.cache_hits
    }
    $statsText = "Qwen $qwenLines  $dot  Piper $piperLines"
    if ($cacheHits -gt 0) { $statsText += "  $dot  Cache $cacheHits" }
    (Find-El 'InlineStatsText').Text = $statsText
    (Find-El 'GreetingText').Text    = Format-GreetingLine $h
    # With no server the button starts one, and only then does it carry a colour (amber: this needs doing).
    (Find-El 'RestartSrvBtn').Content = if ($null -ne $h) { 'Restart' } else { 'Start' }
    Set-ThemeBrush (Find-El 'RestartSrvBtn') 'Ink' $(if ($null -ne $h) { 'ThemeInk' } else { 'ThemeWarn' })

    # The voice in use: its card is raised and shows the word ACTIVE.
    Set-ThemeBrush (Find-El 'TierQwenCard')  'Fill' $(if ($colour -eq 'green') { 'ThemeGlassRaised' } else { 'ThemeGlass' })
    Set-ThemeBrush (Find-El 'TierPiperCard') 'Fill' $(if ($colour -eq 'amber') { 'ThemeGlassRaised' } else { 'ThemeGlass' })
    Set-ThemeBrush (Find-El 'TierWinCard')   'Fill' $(if ($colour -eq 'red')   { 'ThemeGlassRaised' } else { 'ThemeGlass' })
    (Find-El 'TierQwenTag').Visibility    = if ($colour -eq 'green') { 'Visible' } else { 'Collapsed' }
    (Find-El 'TierPiperTag').Visibility   = if ($colour -eq 'amber') { 'Visible' } else { 'Collapsed' }
    (Find-El 'TierWinTag').Visibility     = if ($colour -eq 'red')   { 'Visible' } else { 'Collapsed' }

    $b = Read-BridgeSummary
    (Find-El 'MetaLast').Text = $b.Last
    (Find-El 'MetaWow').Text  = $b.Wow
    if ($script:activeTabIdx -eq 3 -or ($null -ne $h -and $h.PSObject.Properties['downloading_model'] -and $null -ne $h.downloading_model)) {
        Update-ModelsPanel
    }
}

# ---- Voice Model Swapper (GET /models, POST /model, POST /model/delete) ----
$script:modelIds = @('qwen-1.7b', 'qwen-0.6b', 'luxtts')

function Get-LiveModels {
    if ($PreviewState -ne 'auto') {
        return @(
            [pscustomobject]@{ id = 'qwen-1.7b'; name = 'Qwen3-TTS 1.7B'; badge = 'HERO QUALITY'; tagline = 'Richest Kafka likeness and emotional delivery (bundled default).'; size_gb = 4.5; vram_gb = 4.2; speed_hint = '1.7x RT'; installed = $true; active = $true; downloading = $false; download_pct = 100; download_status = ''; download_error = ''; can_delete = $false },
            [pscustomobject]@{ id = 'qwen-0.6b'; name = 'Qwen3-TTS 0.6B'; badge = 'HALF VRAM'; tagline = 'Same Qwen neural voice at half the GPU memory for 8 GB cards.'; size_gb = 2.4; vram_gb = 2.2; speed_hint = '1.7x RT'; installed = $false; active = $false; downloading = $false; download_pct = 0; download_status = ''; download_error = ''; can_delete = $false },
            [pscustomobject]@{ id = 'luxtts'; name = 'LuxTTS Turbo'; badge = 'ULTRA FAST'; tagline = 'Instant 4-step Kafka (~300 ms, tiny VRAM, zero WoW stutter).'; size_gb = 0.6; vram_gb = 0.5; speed_hint = '6-9x RT'; installed = $true; active = $false; downloading = $false; download_pct = 100; download_status = ''; download_error = ''; can_delete = $true }
        )
    }
    try {
        $req = [Net.WebRequest]::Create("http://127.0.0.1:$Port/models")
        $req.Timeout = 700
        $req.ReadWriteTimeout = 700
        $resp = $req.GetResponse()
        try {
            $sr = New-Object IO.StreamReader($resp.GetResponseStream())
            $json = $sr.ReadToEnd()
            $sr.Close()
            $parsed = $json | ConvertFrom-Json
            if ($parsed -and $parsed.PSObject.Properties['models']) { return @($parsed.models) }
        } finally { $resp.Close() }
    } catch { }
    return @()
}

function Invoke-ModelApi([string]$route, [string]$modelId) {
    if ($PreviewState -ne 'auto') { return $null }
    try {
        $bodyBytes = [Text.Encoding]::UTF8.GetBytes((@{ id = $modelId } | ConvertTo-Json -Compress))
        $req = [Net.WebRequest]::Create("http://127.0.0.1:$Port$route")
        $req.Method = 'POST'
        $req.ContentType = 'application/json'
        $req.ContentLength = $bodyBytes.Length
        $req.Timeout = 4000
        $req.ReadWriteTimeout = 4000
        $rs = $req.GetRequestStream()
        $rs.Write($bodyBytes, 0, $bodyBytes.Length)
        $rs.Close()
        $resp = $req.GetResponse()
        try {
            $sr = New-Object IO.StreamReader($resp.GetResponseStream())
            $txt = $sr.ReadToEnd()
            $sr.Close()
            return ($txt | ConvertFrom-Json)
        } finally { $resp.Close() }
    } catch {
        return $null
    }
}

function Update-ModelsPanel {
    $dot = [char]0x00B7
    $list = @(Get-LiveModels)
    if ($list.Count -eq 0) {
        (Find-El 'ModelsNoteText').Text = 'Start server to swap models'
        Update-StudioExtras $false
        return
    }
    $anyDl = $false
    for ($i = 0; $i -lt 3; $i++) {
        $id = $script:modelIds[$i]
        $m = $list | Where-Object { $_.id -eq $id } | Select-Object -First 1
        if (-not $m) { continue }
        (Find-El "ModelName$i").Text  = "$($m.name)"
        (Find-El "ModelBadge$i").Text = "$($m.badge)"
        (Find-El "ModelDesc$i").Text  = "$($m.tagline)"
        $specTxt = "$($m.vram_gb) GB VRAM  $dot  $($m.speed_hint)"
        if (-not $m.installed) { $specTxt += "  $dot  $($m.size_gb) GB HF" }
        (Find-El "ModelSpec$i").Text = $specTxt

        $card = Find-El "ModelCard$i"
        $btn  = Find-El "ModelActBtn$i"
        $del  = Find-El "ModelDelBtn$i"
        $prow = Find-El "ModelProgRow$i"
        $pfil = Find-El "ModelProgFill$i"
        $ptxt = Find-El "ModelProgText$i"

        $del.Visibility = if ($m.can_delete) { 'Visible' } else { 'Collapsed' }
        if ($m.active) {
            Set-ThemeBrush $card 'Fill' 'ThemeGlassRaised'
            Set-ThemeBrush $card 'Edge' 'ThemeOk'
            $btn.Content = 'ACTIVE'
            $btn.IsEnabled = $false
            Set-ThemeBrush $btn 'Ink' 'ThemeOk'
            $prow.Visibility = 'Collapsed'
        } elseif ($m.downloading) {
            $anyDl = $true
            Set-ThemeBrush $card 'Fill' 'ThemeGlassRaised'
            Set-ThemeBrush $card 'Edge' 'ThemeAccent'
            $btn.Content = "$($m.download_pct)%"
            $btn.IsEnabled = $false
            Set-ThemeBrush $btn 'Ink' 'ThemeAccent'
            $prow.Visibility = 'Visible'
            $pfil.Width = [Math]::Max(8, [Math]::Round(420.0 * ([double]$m.download_pct / 100.0)))
            $ptxt.Text = if ($m.download_status) { "$($m.download_status)" } else { "Downloading $($m.name)..." }
            Set-ThemeBrush $ptxt 'Ink' 'ThemeAccent'
        } elseif ($m.installed) {
            Set-ThemeBrush $card 'Fill' 'ThemeGlass'
            Set-ThemeBrush $card 'Edge' 'ThemeEdge'
            $btn.Content = 'USE MODEL'
            $btn.IsEnabled = $true
            Set-ThemeBrush $btn 'Ink' 'ThemeInkHi'
            $prow.Visibility = 'Collapsed'
        } else {
            Set-ThemeBrush $card 'Fill' 'ThemeGlass'
            Set-ThemeBrush $card 'Edge' 'ThemeEdge'
            $btn.Content = 'DOWNLOAD'
            $btn.IsEnabled = $true
            Set-ThemeBrush $btn 'Ink' 'ThemeAccent'
            if ($m.download_error) {
                $prow.Visibility = 'Visible'
                $pfil.Width = 0
                $ptxt.Text = "Download error: $($m.download_error)"
                Set-ThemeBrush $ptxt 'Ink' 'ThemeWarn'
            } else {
                $prow.Visibility = 'Collapsed'
            }
        }
    }
    $activeItem = $list | Where-Object { $_.active } | Select-Object -First 1
    if ($anyDl) {
        (Find-El 'ModelsNoteText').Text = 'Downloading from Hugging Face...'
        $pollTimer.Interval = [TimeSpan]::FromMilliseconds(1200)
    } else {
        (Find-El 'ModelsNoteText').Text = if ($activeItem) { "Active: $($activeItem.name)" } else { "1 active  $dot  Piper covers swaps" }
        $pollTimer.Interval = [TimeSpan]::FromMilliseconds(3500)
    }
    Update-StudioExtras $true
}

for ($mi = 0; $mi -lt 3; $mi++) {
    $capturedIdx = $mi
    (Find-El "ModelActBtn$capturedIdx").Add_Click({
        $id = $script:modelIds[$capturedIdx]
        (Find-El 'ModelsNoteText').Text = "Switching to $id..."
        $res = Invoke-ModelApi '/model' $id
        if ($null -eq $res -and $PreviewState -eq 'auto') {
            (Find-El 'ModelsNoteText').Text = 'Server offline - click Start above first'
        } else {
            Update-ModelsPanel
            Update-LiveStatus
        }
    }.GetNewClosure())
    (Find-El "ModelDelBtn$capturedIdx").Add_Click({
        $id = $script:modelIds[$capturedIdx]
        $ans = [Windows.MessageBox]::Show("Delete the downloaded files for '$id' to free disk space?", 'Koaxia TTS', [Windows.MessageBoxButton]::YesNo, [Windows.MessageBoxImage]::Question)
        if ($ans -eq [Windows.MessageBoxResult]::Yes) {
            [void](Invoke-ModelApi '/model/delete' $id)
            Update-ModelsPanel
        }
    }.GetNewClosure())
}

# ---- Models tab extras: Hugging Face search, voice stability and memory ----
# Each call to the local server goes out as a background WebClient request, and a timer picks the answer up on the
# window's thread (the way the update check works). A slow answer (the hardware probe, a Hugging Face search, a
# download that first checks the repo) never freezes the window, and every call gives up after its own timeout.
$script:studioCalls = @{}
$studioCallPoll = New-Object Windows.Threading.DispatcherTimer
$studioCallPoll.Interval = [TimeSpan]::FromMilliseconds(250)

# A property of a parsed JSON reply, or $null when the reply or the property is missing.
function Get-JsonProp($Obj, [string]$Name) {
    if ($null -eq $Obj) { return $null }
    $p = $Obj.PSObject.Properties[$Name]
    if ($null -eq $p) { return $null }
    return $p.Value
}

# Why a call failed, in a few words: the server's own error when it gave one.
function Get-CallError($Reply, [int]$Code, [string]$Err) {
    $e = "$(Get-JsonProp $Reply 'error')"
    if ($e) { return $e }
    if ($Code -gt 0) { return "HTTP $Code" }
    if ($Err) { return $Err }
    return 'no answer'
}

# Previews and CI shots have no server: they get fixed answers in the same shapes as server/kafkatts.
function Get-StudioPreviewReply([string]$Route, $Body) {
    $gpu = [pscustomobject]@{ name = 'NVIDIA GeForce RTX 3070 Ti'; vram_total_gb = 8.0; vram_free_gb = 6.4; cuda_available = $true; driver = '560.94'; count = 1 }
    $hw = [pscustomobject]@{
        gpu = $gpu
        cpu = [pscustomobject]@{ name = 'AMD Ryzen 7 5800X 8-Core Processor'; physical_cores = 8; logical_threads = 16 }
        ram = [pscustomobject]@{ total_gb = 31.9; available_gb = 18.2 }
        disk_free_gb = 212.5
    }
    if ($Route -eq '/hardware') { return $hw }
    if ($Route -eq '/voice-settings') {
        if ($null -ne $Body) {
            $cons = if ($Body.ContainsKey('consistency')) { "$($Body.consistency)" } else { 'consistent' }
            $idle = if ($Body.ContainsKey('idle_unload_minutes')) { [double]$Body.idle_unload_minutes } else { 0.0 }
            return [pscustomobject]@{ ok = $true; consistency = $cons; seed = 1234; idle_unload_minutes = $idle; restarting = $Body.ContainsKey('consistency') }
        }
        return [pscustomobject]@{ consistency = 'consistent'; seed = 1234; idle_unload_minutes = 0.0; presets = @('deterministic', 'consistent', 'expressive') }
    }
    if ($Route -eq '/unload') { return [pscustomobject]@{ ok = $true; state = 'unloaded' } }
    if ($Route -eq '/hf/cancel') { return [pscustomobject]@{ ok = $true; cancelled = $true } }
    if ($Route -eq '/hf/download') { return [pscustomobject]@{ ok = $true; repo = "$($Body.repo)"; status = "Downloading $($Body.repo)..." } }
    if ($Route -eq '/hf/status') { return [pscustomobject]@{ downloading = $false; repo = $null; pct = 0; status = ''; error = ''; installed_hf = @() } }
    if ($Route -eq '/model') { return [pscustomobject]@{ ok = $true; action = 'switched'; model = "$($Body.id)" } }
    if ($Route -like '/hf/search*') {
        $row = {
            param($repo, $level, $label, $w, $v, $rt, $inst, $id, $gated, $lic)
            [pscustomobject]@{
                repo = $repo; author = $repo.Split('/')[0]; name = $repo.Split('/')[1]; downloads = 1000; likes = 10
                tags = @('text-to-speech', "license:$lic"); gated = $gated; weights_gb = $w; est_vram_gb = $v
                compat_level = $level; compat_label = $label; compat_reason = $label; lightweight = $false; zero_vram = $false
                runtime_support = $rt; runtime_label = $rt; installed = $inst; active = $false; downloading = $false
                download_pct = $(if ($inst) { 100 } else { 0 }); local_id = $id
            }
        }
        return [pscustomobject]@{ ok = $true; query = ''; hardware = $hw; results = @(
            (& $row 'Qwen/Qwen3-TTS-12Hz-0.6B-Base' 'fits' 'FITS VRAM' 1.8 2.65 'native_qwen' $false 'qwen-0.6b' $false 'apache-2.0'),
            (& $row 'YatharthS/LuxTTS' 'fits' 'FITS VRAM' 0.48 1.0 'native_luxtts' $true 'luxtts' $false 'apache-2.0'),
            (& $row 'Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice' 'tight' 'TIGHT WITH WOW' 4.2 5.65 'external_only' $false 'hf:Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice' $false 'apache-2.0'),
            (& $row 'example/gated-tts' 'too_large' 'GATED' 2.0 2.9 'external_only' $false 'hf:example/gated-tts' $true 'other')
        ) }
    }
    return $null
}

# Starts one call. $Key keeps one call of a kind in flight; $Done runs on the window's thread with
# (reply, HTTP status, error text): status 0 means no answer (server offline or timed out).
function Start-StudioCall([string]$Key, [string]$Method, [string]$Route, $Body, [int]$TimeoutSec, [scriptblock]$Done) {
    if ($script:studioCalls.ContainsKey($Key)) { return $false }
    if ($PreviewState -ne 'auto') {
        try { & $Done (Get-StudioPreviewReply $Route $Body) 200 '' } catch { }
        return $true
    }
    $wc = $null
    try {
        # .NET Framework allows two open connections per host: a search and a hardware probe would then hold the
        # health poll (Get-LiveHealth) back until it timed out, and the window would read the server as offline
        $sp = [Net.ServicePointManager]::FindServicePoint((New-Object Uri("http://127.0.0.1:$Port/")))
        if ($sp.ConnectionLimit -lt 16) { $sp.ConnectionLimit = 16 }
        $wc = New-Object Net.WebClient
        $wc.Proxy = $null
        $wc.Encoding = [Text.Encoding]::UTF8
        $uri = "http://127.0.0.1:$Port$Route"
        if ($Method -eq 'POST') {
            $json = if ($null -ne $Body) { ConvertTo-Json -InputObject $Body -Compress } else { '{}' }
            $wc.Headers.Add('Content-Type', 'application/json')
            $task = $wc.UploadStringTaskAsync($uri, 'POST', $json)
        } else {
            $task = $wc.DownloadStringTaskAsync($uri)
        }
        $script:studioCalls[$Key] = @{ Client = $wc; Task = $task; Started = [DateTime]::Now; Timeout = $TimeoutSec; Done = $Done }
        $studioCallPoll.Start()
    } catch {
        try { if ($wc) { $wc.Dispose() } } catch { }
        try { & $Done $null 0 $_.Exception.Message } catch { }
    }
    return $true
}

function Complete-StudioCalls {
    foreach ($key in @($script:studioCalls.Keys)) {
        $c = $script:studioCalls[$key]
        $t = $c.Task
        if (-not $t.IsCompleted) {
            if (([DateTime]::Now - $c.Started).TotalSeconds -lt $c.Timeout) { continue }
            $script:studioCalls.Remove($key)
            try { $c.Client.CancelAsync(); $c.Client.Dispose() } catch { }
            try { & $c.Done $null 0 'timed out' } catch { }
            continue
        }
        $script:studioCalls.Remove($key)
        $reply = $null; $code = 0; $err = ''
        try {
            if ("$($t.Status)" -eq 'RanToCompletion') {
                $code = 200
                $reply = "$($t.Result)" | ConvertFrom-Json
            } elseif ($null -ne $t.Exception) {
                $ex = $t.Exception.InnerException
                if ($null -eq $ex) { $ex = $t.Exception }
                $err = $ex.Message
                # The server answers errors (403 gated, 409 busy, 502 Hugging Face down) with a JSON body too
                if ($ex -is [Net.WebException] -and $null -ne $ex.Response) {
                    $code = [int]$ex.Response.StatusCode
                    $sr = New-Object IO.StreamReader($ex.Response.GetResponseStream())
                    try { $reply = $sr.ReadToEnd() | ConvertFrom-Json } catch { } finally { $sr.Close() }
                }
            }
        } catch { if (-not $err) { $err = $_.Exception.Message } }
        try { $c.Client.Dispose() } catch { }
        try { & $c.Done $reply $code $err } catch {
            if ($env:KAFKA_UI_SHOT) { [Console]::Out.WriteLine("ui-warn: models call ${key}: $($_.Exception.Message)") }
        }
    }
    if ($script:studioCalls.Count -eq 0) { $studioCallPoll.Stop() }
}
$studioCallPoll.Add_Tick({ Complete-StudioCalls })

# ---- This PC (GET /hardware) ----
$script:hwInfo = $null
$script:hwAt = [DateTime]::MinValue

function Format-HardwareLine($Hw) {
    $dot = [char]0x00B7
    if ($null -eq $Hw) { return 'This PC: start the server to check it' }
    $parts = New-Object System.Collections.Generic.List[string]
    $gpu = Get-JsonProp $Hw 'gpu'
    $gName = "$(Get-JsonProp $gpu 'name')" -replace '^NVIDIA GeForce ', '' -replace '^NVIDIA ', ''
    $vram = [double](Get-JsonProp $gpu 'vram_total_gb')
    if ($gName -and $gName -ne 'None / Unknown') {
        if (Get-JsonProp $gpu 'cuda_available') { [void]$parts.Add("$gName $([Math]::Round($vram, 1)) GB VRAM") }
        else { [void]$parts.Add("$gName (no CUDA)") }
    } else {
        [void]$parts.Add('No GPU found')
    }
    $threads = Get-JsonProp (Get-JsonProp $Hw 'cpu') 'logical_threads'
    if ($threads) { [void]$parts.Add("CPU $threads threads") }
    $ram = Get-JsonProp (Get-JsonProp $Hw 'ram') 'total_gb'
    if ($ram) { [void]$parts.Add("$([Math]::Round([double]$ram, 1)) GB RAM") }
    $disk = Get-JsonProp $Hw 'disk_free_gb'
    if ($disk) { [void]$parts.Add("$([Math]::Round([double]$disk)) GB free disk") }
    return 'This PC: ' + ($parts -join "  $dot  ")
}

function Show-Hardware {
    (Find-El 'HfHardwareText').Text = Format-HardwareLine $script:hwInfo
}

function Request-Hardware {
    [void](Start-StudioCall 'hardware' 'GET' '/hardware' $null 15 {
        param($reply, $code, $err)
        $script:hwAt = [DateTime]::Now
        if ($code -eq 200 -and $null -ne $reply) { $script:hwInfo = $reply; Show-Hardware }
        elseif ($null -eq $script:hwInfo) { (Find-El 'HfHardwareText').Text = 'This PC: could not read it just now. It is tried again in a minute.' }
    })
}

# ---- Voice stability and memory (GET/POST /voice-settings, POST /unload) ----
# The server's consistency presets (server/kafkatts/backends.py CONSISTENCY_PRESETS) under plain names.
$script:stabilityPresets = [ordered]@{
    deterministic = @{ Name = 'Steady';     Btn = 'StabilitySteadyBtn' }
    consistent    = @{ Name = 'Balanced';   Btn = 'StabilityBalancedBtn' }
    expressive    = @{ Name = 'Expressive'; Btn = 'StabilityExpressiveBtn' }
}
$script:idleChips = [ordered]@{ 'IdleOffBtn' = 0; 'Idle5Btn' = 5; 'Idle10Btn' = 10; 'Idle30Btn' = 30 }
$script:voiceSettings = $null
$script:voiceSettingsAt = [DateTime]::MinValue

function Get-StabilityName([string]$Preset) {
    $key = "$Preset".Trim().ToLower()
    if ($script:stabilityPresets.Contains($key)) { return $script:stabilityPresets[$key].Name }
    return ''
}

function Format-IdleNote($Minutes) {
    if ($null -eq $Minutes) { return '' }
    $m = [double]$Minutes
    if ($m -le 0) { return 'Stays loaded' }
    return "Unloads after $([Math]::Round($m, 1)) idle min"
}

# One row of chips: the chip in use gets the raised fill, the accent edge and bright text.
function Set-ChipRow([string[]]$Names, [string]$OnName) {
    foreach ($n in $Names) {
        $b = Find-El $n
        if ($n -eq $OnName) {
            Set-ThemeBrush $b 'Fill' 'ThemeGlassRaised'; Set-ThemeBrush $b 'Edge' 'ThemeAccent'; Set-ThemeBrush $b 'Ink' 'ThemeInkHi'
        } else {
            Set-ThemeBrush $b 'Fill' 'ThemeChip'; Set-ThemeBrush $b 'Edge' 'ThemeHairline'; Set-ThemeBrush $b 'Ink' 'ThemeInk'
        }
    }
}

function Show-VoiceSettings {
    $vs = $script:voiceSettings
    $stabBtns = @($script:stabilityPresets.Values | ForEach-Object { $_.Btn })
    $idleBtns = @($script:idleChips.Keys)
    if ($null -eq $vs) {
        Set-ChipRow $stabBtns ''
        Set-ChipRow $idleBtns ''
        return
    }
    $cons = "$(Get-JsonProp $vs 'consistency')".Trim().ToLower()
    $name = Get-StabilityName $cons
    Set-ChipRow $stabBtns $(if ($name) { $script:stabilityPresets[$cons].Btn } else { '' })
    (Find-El 'StabilityNowText').Text = if ($name) { "Now: $name" } else { "Now: $cons" }
    Set-ThemeBrush (Find-El 'StabilityNowText') 'Ink' 'ThemeAccent'

    $idle = Get-JsonProp $vs 'idle_unload_minutes'
    $onIdle = ''
    if ($null -ne $idle) {
        foreach ($k in $script:idleChips.Keys) { if ([double]$script:idleChips[$k] -eq [double]$idle) { $onIdle = $k } }
    }
    Set-ChipRow $idleBtns $onIdle
    (Find-El 'MemoryNoteText').Text = Format-IdleNote $idle
    Set-ThemeBrush (Find-El 'MemoryNoteText') 'Ink' 'ThemeAccent'
}

function Request-VoiceSettings {
    [void](Start-StudioCall 'voice-settings' 'GET' '/voice-settings' $null 5 {
        param($reply, $code, $err)
        $script:voiceSettingsAt = [DateTime]::Now
        if ($code -eq 200 -and $null -ne $reply) { $script:voiceSettings = $reply; Show-VoiceSettings }
    })
}

function Set-VoiceStability([string]$Preset) {
    $name = Get-StabilityName $Preset
    (Find-El 'StabilityNowText').Text = "Setting $name..."
    $started = Start-StudioCall 'voice-settings-set' 'POST' '/voice-settings' @{ consistency = $Preset } 15 {
        param($reply, $code, $err)
        $hint = Find-El 'StabilityHintText'
        if ($code -eq 200 -and $null -ne $reply -and (Get-JsonProp $reply 'ok')) {
            $script:voiceSettings = $reply
            $script:voiceSettingsAt = [DateTime]::Now
            Show-VoiceSettings
            $now = Get-StabilityName "$(Get-JsonProp $reply 'consistency')"
            if (Get-JsonProp $reply 'restarting') {
                $hint.Text = "Reloading the voice as $now. Piper speaks until it is back."
                Set-ThemeBrush $hint 'Ink' 'ThemeWarn'
            } elseif (Get-JsonProp $reply 'resting') {
                $hint.Text = "Voice stability is $now. The voice is resting; the next line wakes it with this."
                Set-ThemeBrush $hint 'Ink' 'ThemeOk'
            } else {
                $hint.Text = "Voice stability is $now."
                Set-ThemeBrush $hint 'Ink' 'ThemeOk'
            }
            Update-LiveStatus
        } else {
            $why = if ($code -eq 0) { 'The server did not answer. Click Start above first.' } else { "Not saved: $(Get-CallError $reply $code $err)" }
            $hint.Text = $why
            Set-ThemeBrush $hint 'Ink' 'ThemeBad'
            Show-VoiceSettings
        }
    }
    if (-not $started) { (Find-El 'StabilityNowText').Text = 'Still saving...' }
}

function Set-IdleUnload([double]$Minutes) {
    (Find-El 'MemoryNoteText').Text = 'Saving...'
    [void](Start-StudioCall 'idle-set' 'POST' '/voice-settings' @{ idle_unload_minutes = $Minutes } 10 {
        param($reply, $code, $err)
        if ($code -eq 200 -and $null -ne $reply -and (Get-JsonProp $reply 'ok')) {
            $script:voiceSettings = $reply
            $script:voiceSettingsAt = [DateTime]::Now
            Show-VoiceSettings
        } else {
            Show-VoiceSettings
            (Find-El 'MemoryNoteText').Text = if ($code -eq 0) { 'Server offline' } else { 'Not saved' }
            Set-ThemeBrush (Find-El 'MemoryNoteText') 'Ink' 'ThemeBad'
        }
    })
}

function Invoke-FreeVram {
    $btn = Find-El 'FreeVramBtn'
    $btn.IsEnabled = $false
    (Find-El 'MemoryNoteText').Text = 'Freeing VRAM...'
    [void](Start-StudioCall 'unload' 'POST' '/unload' @{} 15 {
        param($reply, $code, $err)
        (Find-El 'FreeVramBtn').IsEnabled = $true
        $note = Find-El 'MemoryNoteText'
        if ($code -eq 200 -and $null -ne $reply -and (Get-JsonProp $reply 'ok')) {
            $note.Text = 'VRAM freed. The next line loads the voice again.'
            Set-ThemeBrush $note 'Ink' 'ThemeOk'
            $script:hwAt = [DateTime]::MinValue   # free VRAM changed: read the PC again
        } else {
            $note.Text = if ($code -eq 0) { 'Server offline' } else { "Could not free VRAM: $(Get-CallError $reply $code $err)" }
            Set-ThemeBrush $note 'Ink' 'ThemeBad'
        }
        Update-LiveStatus
    })
}

(Find-El 'StabilitySteadyBtn').Add_Click({ Set-VoiceStability 'deterministic' })
(Find-El 'StabilityBalancedBtn').Add_Click({ Set-VoiceStability 'consistent' })
(Find-El 'StabilityExpressiveBtn').Add_Click({ Set-VoiceStability 'expressive' })
(Find-El 'IdleOffBtn').Add_Click({ Set-IdleUnload 0 })
(Find-El 'Idle5Btn').Add_Click({ Set-IdleUnload 5 })
(Find-El 'Idle10Btn').Add_Click({ Set-IdleUnload 10 })
(Find-El 'Idle30Btn').Add_Click({ Set-IdleUnload 30 })
(Find-El 'FreeVramBtn').Add_Click({ Invoke-FreeVram })

# ---- Find more voices (GET /hf/search, POST /hf/download, GET /hf/status, POST /hf/cancel, POST /model) ----
$script:hfResults = @()
$script:hfQuery = $null
$script:hfWatching = $false
$script:hfLastActiveId = ''

# Whether Kafka can speak with a model: only the engines the server has (Qwen3-TTS Base and LuxTTS), because only
# they clone her voice from refs\kafka_ref_clean.wav (models.py classify_runtime_support).
function Test-HfUsable($R) { return ("$(Get-JsonProp $R 'runtime_support')" -like 'native_*') }

# The fit badge: how well a model runs on this PC (models.py evaluate_hf_compat: compat_level).
function Get-HfFit($R) {
    if (Get-JsonProp $R 'gated') { return @{ Text = 'Needs login'; Ink = 'ThemeWarn' } }
    switch ("$(Get-JsonProp $R 'compat_level')") {
        'fits'      { return @{ Text = 'Runs great'; Ink = 'ThemeOk' } }
        'tight'     { return @{ Text = 'Runs'; Ink = 'ThemeAccent' } }
        'cpu_only'  { return @{ Text = 'Runs'; Ink = 'ThemeAccent' } }
        'too_large' { return @{ Text = 'Too big'; Ink = 'ThemeBad' } }
    }
    return @{ Text = 'Size unknown'; Ink = 'ThemeInkMuted' }
}

# The row's button: Use (installed and Kafka can speak with it), Download, or a word that says why not.
function Get-HfAction($R, [string]$ActiveId) {
    $usable = Test-HfUsable $R
    $id = "$(Get-JsonProp $R 'local_id')"
    if (Get-JsonProp $R 'gated') { return @{ Text = 'LOGIN NEEDED'; Enabled = $false; Kind = ''; Ink = 'ThemeWarn' } }
    if ($usable -and $ActiveId -and $id -eq $ActiveId) { return @{ Text = 'ACTIVE'; Enabled = $false; Kind = ''; Ink = 'ThemeOk' } }
    if (Get-JsonProp $R 'downloading') { return @{ Text = "$([int](Get-JsonProp $R 'download_pct'))%"; Enabled = $false; Kind = ''; Ink = 'ThemeAccent' } }
    if (Get-JsonProp $R 'installed') {
        if ($usable) { return @{ Text = 'USE'; Enabled = $true; Kind = 'use'; Ink = 'ThemeInkHi' } }
        return @{ Text = 'DOWNLOADED'; Enabled = $false; Kind = ''; Ink = 'ThemeInkMuted' }
    }
    if ("$(Get-JsonProp $R 'compat_level')" -eq 'too_large') { return @{ Text = 'TOO BIG'; Enabled = $false; Kind = ''; Ink = 'ThemeInkMuted' } }
    return @{ Text = 'DOWNLOAD'; Enabled = $true; Kind = 'download'; Ink = 'ThemeAccent' }
}

function Format-HfMeta($R) {
    $dot = [char]0x00B7
    $parts = New-Object System.Collections.Generic.List[string]
    $author = "$(Get-JsonProp $R 'author')"
    if ($author) { [void]$parts.Add($author) }
    $w = Get-JsonProp $R 'weights_gb'
    [void]$parts.Add($(if ($null -ne $w) { "$([Math]::Round([double]$w, 2)) GB on disk" } else { 'size unknown' }))
    $v = Get-JsonProp $R 'est_vram_gb'
    if ("$(Get-JsonProp $R 'compat_level')" -eq 'cpu_only') { [void]$parts.Add('CPU only') }
    elseif ($null -ne $v) { [void]$parts.Add("~$([Math]::Round([double]$v, 1)) GB VRAM") }
    $lic = @(@(Get-JsonProp $R 'tags') | Where-Object { "$_" -like 'license:*' } | Select-Object -First 1)
    [void]$parts.Add($(if ($lic.Count -gt 0) { "$($lic[0])".Substring(8) } else { 'license not listed' }))
    return ($parts -join "  $dot  ")
}

function Format-HfNote($R) {
    if (Get-JsonProp $R 'gated') { return 'Needs a Hugging Face login, so Koaxia TTS cannot download it.' }
    switch ("$(Get-JsonProp $R 'runtime_support')") {
        'native_qwen'   { return 'Qwen3-TTS Base: clones Kafka from refs\kafka_ref_clean.wav.' }
        'native_luxtts' { return 'LuxTTS: clones Kafka from refs\kafka_ref_short.wav (4.75 s).' }
    }
    return 'Download only: it cannot clone Kafka from her reference clip.'
}

function Get-HfActiveId {
    $id = Get-JsonProp $script:lastHealth 'model_id'
    if ($id) { return "$id" }
    return ''
}

function New-HfRow($R, [string]$ActiveId) {
    $fit = Get-HfFit $R
    $act = Get-HfAction $R $ActiveId
    $row = New-Object Windows.Controls.Border
    $row.Style = $window.FindResource('KWellCard')
    Set-ThemeBrush $row 'Fill' 'ThemeWell'
    Set-ThemeBrush $row 'Edge' $(if ($act.Text -eq 'ACTIVE') { 'ThemeOk' } else { 'ThemeHairline' })
    $row.Padding = New-Object Windows.Thickness(12, 8, 12, 8)
    $row.Margin = New-Object Windows.Thickness(0, 0, 0, 8)

    $grid = New-Object Windows.Controls.Grid
    $c0 = New-Object Windows.Controls.ColumnDefinition; $c0.Width = New-Object Windows.GridLength(1, [Windows.GridUnitType]::Star)
    $c1 = New-Object Windows.Controls.ColumnDefinition; $c1.Width = [Windows.GridLength]::Auto
    $grid.ColumnDefinitions.Add($c0); $grid.ColumnDefinitions.Add($c1)

    $left = New-Object Windows.Controls.StackPanel
    $left.Margin = New-Object Windows.Thickness(0, 0, 12, 0)
    $left.VerticalAlignment = 'Center'
    $top = New-Object Windows.Controls.StackPanel
    $top.Orientation = 'Horizontal'
    $name = New-Object Windows.Controls.TextBlock
    $name.Style = $window.FindResource('KTextHeading')
    $name.FontSize = 13
    $name.Text = "$(Get-JsonProp $R 'name')"
    $name.ToolTip = "$(Get-JsonProp $R 'repo')"
    $name.TextTrimming = 'CharacterEllipsis'
    $name.MaxWidth = 330
    Set-ThemeBrush $name 'Ink' 'ThemeInkHi'
    $badge = New-Object Windows.Controls.TextBlock
    $badge.Style = $window.FindResource('KTextLabel')
    $badge.Text = $fit.Text.ToUpper()
    $badge.VerticalAlignment = 'Center'
    $badge.Margin = New-Object Windows.Thickness(10, 0, 0, 0)
    $badge.ToolTip = "$(Get-JsonProp $R 'compat_reason')"
    Set-ThemeBrush $badge 'Ink' $fit.Ink
    [void]$top.Children.Add($name); [void]$top.Children.Add($badge)
    $meta = New-Object Windows.Controls.TextBlock
    $meta.Style = $window.FindResource('KTextMeta')
    $meta.Text = Format-HfMeta $R
    $meta.Margin = New-Object Windows.Thickness(0, 3, 0, 0)
    $meta.TextTrimming = 'CharacterEllipsis'
    Set-ThemeBrush $meta 'Ink' 'ThemeInk'
    $note = New-Object Windows.Controls.TextBlock
    $note.Style = $window.FindResource('KTextMeta')
    $note.Text = Format-HfNote $R
    $note.Margin = New-Object Windows.Thickness(0, 2, 0, 0)
    $note.TextTrimming = 'CharacterEllipsis'
    Set-ThemeBrush $note 'Ink' $(if (Get-JsonProp $R 'gated') { 'ThemeWarn' } else { 'ThemeInkMuted' })
    [void]$left.Children.Add($top); [void]$left.Children.Add($meta); [void]$left.Children.Add($note)
    [Windows.Controls.Grid]::SetColumn($left, 0)

    $btn = New-Object Windows.Controls.Button
    $btn.Style = $window.FindResource('KBtnGlass')
    $btn.Height = 32
    $btn.MinWidth = 104
    $btn.Padding = New-Object Windows.Thickness(14, 0, 14, 0)
    $btn.VerticalAlignment = 'Center'
    $btn.Content = $act.Text
    $btn.IsEnabled = $act.Enabled
    Set-ThemeBrush $btn 'Ink' $act.Ink
    $btn.Tag = @{ Kind = $act.Kind; Repo = "$(Get-JsonProp $R 'repo')"; Id = "$(Get-JsonProp $R 'local_id')"; Name = "$(Get-JsonProp $R 'name')" }
    $btn.ToolTip = if ($act.Kind -eq 'use') { 'Switch Kafka to this model' } elseif ($act.Kind -eq 'download') { 'Download from Hugging Face' } else { Format-HfNote $R }
    $btn.Add_Click({
        param($s, $e)
        $t = $s.Tag
        if ($t.Kind -eq 'use') { Invoke-HfUse $t.Id $t.Name } elseif ($t.Kind -eq 'download') { Start-HfDownload $t.Repo }
    })
    [Windows.Controls.Grid]::SetColumn($btn, 1)
    [void]$grid.Children.Add($left); [void]$grid.Children.Add($btn)
    $row.Child = $grid
    return $row
}

function Show-HfResults {
    $list = Find-El 'HfResultsList'
    $list.Children.Clear()
    if ($null -eq $script:hfQuery) { return }
    $all = @($script:hfResults)
    $showAll = [bool](Find-El 'HfShowAllCheck').IsChecked
    $usable = @($all | Where-Object { Test-HfUsable $_ })
    $other = @($all | Where-Object { -not (Test-HfUsable $_) })
    $shown = if ($showAll) { @($usable) + @($other) } else { @($usable) }
    $activeId = Get-HfActiveId
    $script:hfLastActiveId = $activeId
    foreach ($r in $shown) { [void]$list.Children.Add((New-HfRow $r $activeId)) }

    $status = Find-El 'HfStatusText'
    if ($all.Count -eq 0) {
        $status.Text = if ($script:hfQuery) { "No text-to-speech models found for '$($script:hfQuery)'." } else { 'No text-to-speech models found.' }
    } elseif ($showAll) {
        $status.Text = "$($all.Count) models found. Kafka can speak with $($usable.Count) of them."
    } else {
        $more = if ($other.Count -gt 0) { " $($other.Count) more cannot clone her voice (tick the box to see them)." } else { '' }
        $status.Text = if ($usable.Count -gt 0) { "Kafka can speak with $($usable.Count) of these models.$more" } else { "None of these models can clone Kafka's voice.$more" }
    }
    Set-ThemeBrush $status 'Ink' 'ThemeInkMuted'
}

function Start-HfSearch {
    $q = (Find-El 'HfSearchBox').Text.Trim()
    $status = Find-El 'HfStatusText'
    $route = '/hf/search?limit=20&q=' + [Uri]::EscapeDataString($q)
    $started = Start-StudioCall 'hf-search' 'GET' $route $null 30 {
        param($reply, $code, $err)
        (Find-El 'HfSearchBtn').IsEnabled = $true
        $status = Find-El 'HfStatusText'
        $hw = Get-JsonProp $reply 'hardware'
        if ($null -ne $hw) { $script:hwInfo = $hw; $script:hwAt = [DateTime]::Now; Show-Hardware }
        if ($code -eq 200 -and (Get-JsonProp $reply 'ok')) {
            $script:hfQuery = "$(Get-JsonProp $reply 'query')"
            $script:hfResults = @(Get-JsonProp $reply 'results')
            Show-HfResults
        } elseif ($code -eq 0) {
            $status.Text = 'The server did not answer. Click Start above first, then search again.'
            Set-ThemeBrush $status 'Ink' 'ThemeBad'
        } else {
            $status.Text = 'Could not reach Hugging Face. Check the internet connection and try again.'
            $status.ToolTip = "$(Get-JsonProp $reply 'error')"
            Set-ThemeBrush $status 'Ink' 'ThemeWarn'
        }
    }
    if ($started -and $PreviewState -eq 'auto') {
        (Find-El 'HfSearchBtn').IsEnabled = $false
        $status.Text = 'Searching Hugging Face...'
        Set-ThemeBrush $status 'Ink' 'ThemeAccent'
    }
}

function Set-HfProgress([bool]$Show, [int]$Pct, [string]$Text, [string]$Ink) {
    $row = Find-El 'HfProgRow'
    $row.Visibility = if ($Show) { 'Visible' } else { 'Collapsed' }
    if (-not $Show) { return }
    $trackW = (Find-El 'HfProgTrack').ActualWidth
    if ($trackW -le 0) { $trackW = 480 }
    (Find-El 'HfProgFill').Width = [Math]::Max(8, [Math]::Round($trackW * ([Math]::Min(100, [Math]::Max(0, $Pct)) / 100.0)))
    $pt = Find-El 'HfProgText'
    $pt.Text = $Text
    Set-ThemeBrush $pt 'Ink' $Ink
    Set-ThemeBrush (Find-El 'HfProgFill') 'Fill' $Ink
}

# Marks a repo in the shown results (downloading, installed) and draws the list again.
function Update-HfResultFlags([string]$Repo, [bool]$Downloading, [int]$Pct, $InstalledHf) {
    $installed = @{}
    foreach ($i in @($InstalledHf)) { $ir = "$(Get-JsonProp $i 'repo')"; if ($ir) { $installed[$ir.ToLower()] = $true } }
    foreach ($r in @($script:hfResults)) {
        $rr = "$(Get-JsonProp $r 'repo')".ToLower()
        $isDl = ($Downloading -and $Repo -and $rr -eq $Repo.ToLower())
        $r.downloading = $isDl
        if ($isDl) { $r.download_pct = $Pct }
        if ($installed.ContainsKey($rr)) { $r.installed = $true }
    }
    Show-HfResults
}

function Start-HfDownload([string]$Repo) {
    Set-HfProgress $true 1 "Checking $Repo on Hugging Face..." 'ThemeAccent'
    [void](Start-StudioCall 'hf-download' 'POST' '/hf/download' @{ repo = $Repo } 30 {
        param($reply, $code, $err)
        $status = Find-El 'HfStatusText'
        $repo = "$(Get-JsonProp $reply 'repo')"
        if (($code -eq 200 -or $code -eq 202) -and (Get-JsonProp $reply 'ok')) {
            $script:hfWatching = $true
            Set-HfProgress $true 1 "Downloading $repo..." 'ThemeAccent'
            Update-HfResultFlags $repo $true 1 @()
            $pollTimer.Interval = [TimeSpan]::FromMilliseconds(1200)
            Request-HfStatus
            return
        }
        Set-HfProgress $false 0 '' 'ThemeAccent'
        if (Get-JsonProp $reply 'gated') {
            $status.Text = 'That model needs a Hugging Face login, so Koaxia TTS cannot download it.'
            Set-ThemeBrush $status 'Ink' 'ThemeWarn'
        } elseif ($code -eq 409) {
            $status.Text = 'Another download is running. Wait for it, or cancel it, then try again.'
            Set-ThemeBrush $status 'Ink' 'ThemeWarn'
        } elseif ($code -eq 0) {
            $status.Text = 'The server did not answer. Click Start above first.'
            Set-ThemeBrush $status 'Ink' 'ThemeBad'
        } else {
            $status.Text = "Download failed: $(Get-CallError $reply $code $err)"
            Set-ThemeBrush $status 'Ink' 'ThemeBad'
        }
    })
}

function Request-HfStatus {
    [void](Start-StudioCall 'hf-status' 'GET' '/hf/status' $null 5 {
        param($reply, $code, $err)
        if ($code -ne 200 -or $null -eq $reply) { return }
        $repo = "$(Get-JsonProp $reply 'repo')"
        $pct = [int](Get-JsonProp $reply 'pct')
        if (Get-JsonProp $reply 'downloading') {
            $script:hfWatching = $true
            $msg = "$(Get-JsonProp $reply 'status')"
            if (-not $msg) { $msg = "Downloading $repo..." }
            Set-HfProgress $true $pct "$pct%  $([char]0x00B7)  $msg" 'ThemeAccent'
            Update-HfResultFlags $repo $true $pct (Get-JsonProp $reply 'installed_hf')
            return
        }
        if (-not $script:hfWatching) { return }
        # The download this panel was watching has ended: say how
        $script:hfWatching = $false
        $errText = "$(Get-JsonProp $reply 'error')"
        if ($errText -like 'gated*') {
            Set-HfProgress $true 0 'That model needs a Hugging Face login, so Koaxia TTS cannot download it.' 'ThemeWarn'
        } elseif ($errText -eq 'cancelled') {
            Set-HfProgress $true 0 'Download cancelled.' 'ThemeInkMuted'
        } elseif ($errText) {
            Set-HfProgress $true 0 "Download failed: $errText" 'ThemeBad'
        } else {
            Set-HfProgress $true 100 'Download finished. Models Kafka can speak with now say Use.' 'ThemeOk'
        }
        Update-HfResultFlags '' $false 0 (Get-JsonProp $reply 'installed_hf')
        Update-LiveStatus
    })
}

function Stop-HfDownload {
    (Find-El 'HfProgText').Text = 'Cancelling...'
    [void](Start-StudioCall 'hf-cancel' 'POST' '/hf/cancel' @{} 5 {
        param($reply, $code, $err)
        Request-HfStatus
    })
}

function Invoke-HfUse([string]$Id, [string]$Name) {
    $status = Find-El 'HfStatusText'
    $status.Text = "Switching to $Name..."
    Set-ThemeBrush $status 'Ink' 'ThemeAccent'
    [void](Start-StudioCall 'hf-use' 'POST' '/model' @{ id = $Id } 20 {
        param($reply, $code, $err)
        $status = Find-El 'HfStatusText'
        if ($code -ge 200 -and $code -lt 300 -and (Get-JsonProp $reply 'ok')) {
            $status.Text = if ("$(Get-JsonProp $reply 'action')" -eq 'downloading') { 'Downloading it first. Kafka switches to it when it is ready.' } else { 'Switching models. Piper speaks while the new one loads.' }
            Set-ThemeBrush $status 'Ink' 'ThemeOk'
        } elseif ($code -eq 0) {
            $status.Text = 'The server did not answer. Click Start above first.'
            Set-ThemeBrush $status 'Ink' 'ThemeBad'
        } else {
            $status.Text = "Could not switch: $(Get-CallError $reply $code $err)"
            Set-ThemeBrush $status 'Ink' 'ThemeBad'
        }
        Update-LiveStatus
    })
}

(Find-El 'HfSearchBtn').Add_Click({ Start-HfSearch })
(Find-El 'HfSearchBox').Add_KeyDown({
    param($s, $e)
    if ($e.Key -eq [Windows.Input.Key]::Return) { $e.Handled = $true; Start-HfSearch }
})
(Find-El 'HfShowAllCheck').Add_Click({ Show-HfResults })
(Find-El 'HfCancelBtn').Add_Click({ Stop-HfDownload })

# Called by Update-ModelsPanel (each poll while the Models tab is open, or while a model downloads). Starts only
# the calls that are due, so a poll costs nothing when everything is fresh.
function Update-StudioExtras([bool]$Online) {
    try {
        $onTab = ($script:activeTabIdx -eq 3)
        $now = [DateTime]::Now
        if (-not $Online -and $PreviewState -eq 'auto') {
            if ($onTab) {
                (Find-El 'HfHardwareText').Text = Format-HardwareLine $script:hwInfo
                (Find-El 'StabilityNowText').Text = 'Server offline'
                Set-ThemeBrush (Find-El 'StabilityNowText') 'Ink' 'ThemeInkMuted'
                (Find-El 'MemoryNoteText').Text = 'Server offline'
                Set-ThemeBrush (Find-El 'MemoryNoteText') 'Ink' 'ThemeInkMuted'
            }
            return
        }
        if ($onTab -and ($now - $script:hwAt).TotalSeconds -gt 60) { $script:hwAt = $now; Request-Hardware }
        if ($onTab -and ($now - $script:voiceSettingsAt).TotalSeconds -gt 20) { $script:voiceSettingsAt = $now; Request-VoiceSettings }
        $dl = Get-JsonProp $script:lastHealth 'downloading_model'
        if ($null -ne $dl -or $script:hfWatching) {
            Request-HfStatus
            $pollTimer.Interval = [TimeSpan]::FromMilliseconds(1200)
        }
        # The model in use changed (here, on a card, or from the tray): the result rows show it
        if ($onTab -and $null -ne $script:hfQuery -and (Get-HfActiveId) -ne $script:hfLastActiveId) { Show-HfResults }
    } catch {
        if ($env:KAFKA_UI_SHOT) { [Console]::Out.WriteLine("ui-warn: models extras: $($_.Exception.Message)") }
    }
}

# ---- Voice chat: the typed line and Kafka's answer as two bubbles, with Up / Down history like WoW's chat ----
$script:speakProc = $null
$script:speakStartedAt = $null
$script:activeReplyTag = $null
$script:chatHistory = New-Object System.Collections.Generic.List[string]
$script:historyIdx = -1

# Adds one bubble to the chat. Kafka's is raised glass on the left; the player's is a quiet tint of the brand on the
# right, so the two voices differ by more than the side they sit on. Returns the bubble's header line (name and
# time, "Kafka  12:06"); its Tag keeps that text, so a status can be written after it later ("...  speaking...").
function Add-ChatBubble([string]$Sender, [string]$Body, [bool]$IsPlayer = $false) {
    $list = Find-El 'ChatList'
    $border = New-Object Windows.Controls.Border
    $border.CornerRadius = New-Object Windows.CornerRadius(12)
    $border.Padding = New-Object Windows.Thickness(12, 8, 12, 8)
    $border.Margin  = if ($IsPlayer) { New-Object Windows.Thickness(80, 0, 0, 8) } else { New-Object Windows.Thickness(0, 0, 80, 8) }
    $border.HorizontalAlignment = if ($IsPlayer) { 'Right' } else { 'Left' }
    $border.BorderThickness = New-Object Windows.Thickness(1)
    if ($IsPlayer) { $border.Background = Brush '#33DB2F8C' } else { Set-ThemeBrush $border 'Fill' 'ThemeGlassRaised' }
    Set-ThemeBrush $border 'Edge' 'ThemeHairline'
    $tx = New-Object Windows.Media.TranslateTransform(0, 6)
    $border.RenderTransform = $tx

    $sp = New-Object Windows.Controls.StackPanel
    $hdr = New-Object Windows.Controls.TextBlock
    $hdr.Style = $window.Resources['KTextMeta']
    $hdr.Text = "$Sender  $((Get-Date).ToString('HH:mm'))"
    $hdr.Tag = $hdr.Text
    $hdr.Margin = New-Object Windows.Thickness(0, 0, 0, 4)
    # On the tinted bubble the muted ink would be too faint, so the player's header takes the body ink.
    Set-ThemeBrush $hdr 'Ink' $(if ($IsPlayer) { 'ThemeInk' } else { 'ThemeInkMuted' })

    $msg = New-Object Windows.Controls.TextBlock
    $msg.Style = $window.Resources['KTextBody']
    $msg.Text = $Body
    Set-ThemeBrush $msg 'Ink' 'ThemeInkHi'

    [void]$sp.Children.Add($hdr)
    [void]$sp.Children.Add($msg)
    $border.Child = $sp
    [void]$list.Children.Add($border)
    (Find-El 'ChatEmptyHint').Visibility = 'Collapsed'
    (Find-El 'ClearChatBtn').IsEnabled = $true

    try {
        $ease = New-Object Windows.Media.Animation.CubicEase
        $ease.EasingMode = [Windows.Media.Animation.EasingMode]::EaseOut
        $fade = New-Object Windows.Media.Animation.DoubleAnimation(0.0, 1.0, [TimeSpan]::FromMilliseconds(170))
        $fade.EasingFunction = $ease
        $border.BeginAnimation([Windows.UIElement]::OpacityProperty, $fade)
        $rise = New-Object Windows.Media.Animation.DoubleAnimation(6.0, 0.0, [TimeSpan]::FromMilliseconds(185))
        $rise.EasingFunction = $ease
        $tx.BeginAnimation([Windows.Media.TranslateTransform]::YProperty, $rise)
    } catch { }

    (Find-El 'ChatScroll').ScrollToEnd()
    return $hdr
}

function Stop-ActiveSpeech {
    if ($script:speakProc -and -not $script:speakProc.HasExited) {
        try { $script:speakProc.Kill() } catch { }
        if ($script:activeReplyTag) {
            $script:activeReplyTag.Text = "$($script:activeReplyTag.Tag)  $([char]0x00B7)  stopped"
            $script:activeReplyTag = $null
        }
        (Find-El 'StopSpeakBtn').IsEnabled = $false
        (Find-El 'SpeakFeedback').Text = 'Speech stopped'
        Set-ThemeBrush (Find-El 'SpeakFeedback') 'Ink' 'ThemeInkMuted'
    }
}

function Invoke-SpeakLine([string]$line) {
    if (-not $line -or -not $line.Trim()) { return }
    $cleanLine = $line.Trim()
    Stop-ActiveSpeech
    Select-HelperTab 0

    if ($script:chatHistory.Count -eq 0 -or $script:chatHistory[$script:chatHistory.Count - 1] -ne $cleanLine) {
        [void]$script:chatHistory.Add($cleanLine)
    }
    $script:historyIdx = $script:chatHistory.Count

    # Which voice will answer (named in the bubble header and the feedback line), with that voice's state colour.
    $engine = ''
    $stateKey = 'ThemeAccent'
    if ($null -ne $script:lastHealth) {
        if ("$($script:lastHealth.state)" -eq 'ready') {
            $engine = 'Qwen3-TTS 1.7B'
        } elseif ("$($script:lastHealth.voice)" -eq 'piper') {
            $engine = 'Piper CPU'; $stateKey = 'ThemeWarn'
        }
    } else {
        $engine = 'Backup voice'; $stateKey = 'ThemeBad'
    }

    $dot = [char]0x00B7
    [void](Add-ChatBubble $script:playerName $cleanLine $true)
    $script:activeReplyTag = Add-ChatBubble 'Kafka' $cleanLine $false
    if ($engine) { $script:activeReplyTag.Tag = "$($script:activeReplyTag.Tag)  $dot  $engine" }
    $script:activeReplyTag.Text = "$($script:activeReplyTag.Tag)  $dot  speaking..."
    $script:speakStartedAt = Get-Date
    (Find-El 'StopSpeakBtn').IsEnabled = $true
    (Find-El 'SpeakFeedback').Text = if ($engine) { "Speaking with $engine..." } else { 'Speaking...' }
    Set-ThemeBrush (Find-El 'SpeakFeedback') 'Ink' $stateKey

    $vEsc = $VoiceName.Replace("'", "''")
    $tEsc = $cleanLine.Replace("'", "''")
    $cmd = @"
`$sp = New-Object -ComObject SAPI.SpVoice
`$v = @(`$sp.GetVoices() | Where-Object { `$_.GetDescription() -eq '$vEsc' }) | Select-Object -First 1
if (`$v) { `$sp.Voice = `$v }
`$sp.Speak('$tEsc') | Out-Null
"@
    $b64 = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($cmd))
    $script:speakProc = Start-Process -FilePath (Join-Path $PSHOME 'powershell.exe') -WindowStyle Hidden -PassThru `
        -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-EncodedCommand', $b64
}

# ---- Window Chrome, Global Keyboard Shortcuts & Actions ----
(Find-El 'DragBar').Add_MouseLeftButtonDown({ try { $window.DragMove() } catch { } })
(Find-El 'MinBtn').Add_Click({ $window.WindowState = 'Minimized' })
(Find-El 'CloseBtn').Add_Click({ Stop-ActiveSpeech; $window.Close() })
(Find-El 'TjxBadge').Add_MouseLeftButtonUp({ Start-Process $ProjectGitHub })
(Find-El 'FooterGh').Add_MouseLeftButtonUp({ Start-Process $ProjectGitHub })
(Find-El 'RefreshBtn').Add_Click({ Update-LiveStatus; Update-PcHealthChecks; Update-WowAddonDetection })

$window.Add_PreviewKeyDown({
    param($s, $e)
    $ctrl = ([Windows.Input.Keyboard]::Modifiers -band [Windows.Input.ModifierKeys]::Control) -ne 0
    if ($ctrl -and $e.Key -eq [Windows.Input.Key]::D1) { $e.Handled = $true; Select-HelperTab 0; return }
    if ($ctrl -and $e.Key -eq [Windows.Input.Key]::D2) { $e.Handled = $true; Select-HelperTab 1; return }
    if ($ctrl -and $e.Key -eq [Windows.Input.Key]::D3) { $e.Handled = $true; Select-HelperTab 2; return }
    if ($e.Key -eq [Windows.Input.Key]::F5) { $e.Handled = $true; Update-LiveStatus; Update-PcHealthChecks; Update-WowAddonDetection; return }
    if ($e.Key -eq [Windows.Input.Key]::Escape) {
        if ($script:speakProc -and -not $script:speakProc.HasExited) {
            $e.Handled = $true
            Stop-ActiveSpeech
        }
    }
})

function Send-ChatInput {
    $box = Find-El 'SpeakInput'
    $txt = $box.Text.Trim()
    if (-not $txt) { return }
    $box.Text = ''
    Invoke-SpeakLine $txt
    $box.Focus() | Out-Null
}
(Find-El 'SpeakBtn').Add_Click({ Send-ChatInput })
(Find-El 'StopSpeakBtn').Add_Click({ Stop-ActiveSpeech })
(Find-El 'ClearChatBtn').Add_Click({
    # An empty chat shows its hint and has nothing left to clear.
    (Find-El 'ChatList').Children.Clear()
    (Find-El 'ChatEmptyHint').Visibility = 'Visible'
    (Find-El 'ClearChatBtn').IsEnabled = $false
    (Find-El 'SpeakInput').Focus() | Out-Null
})
# A name still being typed is saved first, so the greeting always says the name in the box
(Find-El 'PlayGreetingBtn').Add_Click({ Save-PlayerName; Invoke-SpeakLine (Format-GreetingLine $script:lastHealth) })

(Find-El 'SpeakInput').Add_PreviewKeyDown({
    param($s, $e)
    if ($e.Key -eq [Windows.Input.Key]::Return) {
        $e.Handled = $true
        Send-ChatInput
    } elseif ($e.Key -eq [Windows.Input.Key]::Up -and $script:chatHistory.Count -gt 0) {
        $e.Handled = $true
        if ($script:historyIdx -gt 0) { $script:historyIdx-- }
        $s.Text = $script:chatHistory[$script:historyIdx]
        $s.CaretIndex = $s.Text.Length
    } elseif ($e.Key -eq [Windows.Input.Key]::Down -and $script:chatHistory.Count -gt 0) {
        $e.Handled = $true
        if ($script:historyIdx -lt ($script:chatHistory.Count - 1)) {
            $script:historyIdx++
            $s.Text = $script:chatHistory[$script:historyIdx]
            $s.CaretIndex = $s.Text.Length
        } else {
            $script:historyIdx = $script:chatHistory.Count
            $s.Text = ''
        }
    }
})

$script:savedBadgeTicks = 0
# The name as Kafka will say it: one line of at most 24 characters. Curly quotes become a plain apostrophe (the
# speech command quotes the line in single quotes), and the marks that mean something in a spoken line go:
# {skull} raid icons, [item] links, <tags> and double quotes. An empty name stays empty (Kafka then says "Hi there").
function Get-CleanPlayerName([string]$Raw) {
    $val = "$Raw"
    foreach ($q in @(0x2018, 0x2019, 0x201A, 0x201B, 0x00B4, 0x0060)) { $val = $val.Replace([string][char]$q, "'") }
    $val = $val -replace '\{[^}]*\}|\[[^\]]*\]|<[^>]*>', ' ' -replace '[\x00-\x1F\x7F{}\[\]<>"]', '' -replace '\s+', ' '
    $val = $val.Trim()
    if ($val.Length -gt 24) { $val = $val.Substring(0, 24).Trim() }
    return $val
}

function Save-PlayerName {
    $box = Find-El 'PlayerEditBox'
    $val = Get-CleanPlayerName $box.Text
    if ($box.Text -ne $val) { $box.Text = $val }
    if ($val -eq $script:playerName) { return }
    $script:playerName = $val
    try {
        if (-not (Test-Path $UserSettingsKey)) { New-Item -Path $UserSettingsKey -Force | Out-Null }
        Set-ItemProperty -Path $UserSettingsKey -Name 'PlayerName' -Value $val
    } catch { }
    (Find-El 'GreetingText').Text = Format-GreetingLine $script:lastHealth
    (Find-El 'NameSavedBadge').Visibility = 'Visible'
    $script:savedBadgeTicks = 30
    (Find-El 'SpeakFeedback').Text = "Greeting name saved as '$val'"
    Set-ThemeBrush (Find-El 'SpeakFeedback') 'Ink' 'ThemeOk'
}
(Find-El 'PlayerEditBox').Add_KeyDown({
    param($s, $e)
    if ($e.Key -eq [Windows.Input.Key]::Return) { $e.Handled = $true; Save-PlayerName; (Find-El 'SpeakInput').Focus() | Out-Null }
})
(Find-El 'PlayerEditBox').Add_LostFocus({ Save-PlayerName })

(Find-El 'PresetRaidBtn').Add_Click({ Invoke-SpeakLine "Kill {skull} first, then {cross}. Tank, pick up the adds." })
(Find-El 'PresetItemBtn').Add_Click({ Invoke-SpeakLine 'Did someone say [Thunderfury, Blessed Blade of the Windseeker]?' })
(Find-El 'PresetPullBtn').Add_Click({ Invoke-SpeakLine 'Pulling in three, two, one. Pop lust on pull!' })
(Find-El 'PresetWelcomeBtn').Add_Click({ Invoke-SpeakLine "Hey $($script:playerName), ready check is up. Drop a feast when you zone in." })

$script:copySpTicks = 0
(Find-El 'CopySpBtn').Add_Click({
    try { [Windows.Clipboard]::SetText('/sp') } catch { }
    (Find-El 'CopySpLabel').Text = 'COPIED /sp'
    $script:copySpTicks = 26
})

(Find-El 'OpenGuideBtn').Add_Click({
    $g = Join-Path $Here 'tutorial.html'
    if (-not (Test-Path -LiteralPath $g)) { $g = Join-Path $AppRoot 'tutorial.html' }
    if (Test-Path -LiteralPath $g) { Start-Process $g }
})
(Find-El 'RestartSrvBtn').Add_Click({
    $helper = Join-Path $AppRoot 'tray-helper.ps1'
    if (-not (Test-Path -LiteralPath $helper)) { $helper = Join-Path $Here 'tray-helper.ps1' }
    if (Test-Path -LiteralPath $helper) {
        $action = if ($null -ne $script:lastHealth) { 'Restart' } else { 'Start' }
        (Find-El 'StateLineText').Text = ($action + 'ing TTS server...')
        Set-ThemeBrush (Find-El 'StateLineText') 'Ink' 'ThemeWarn'
        Set-ThemeBrush (Find-El 'StateDot') 'Dot' 'ThemeWarn'
        Start-Process -FilePath (Join-Path $PSHOME 'powershell.exe') -WindowStyle Hidden `
            -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$helper`"", '-Action', $action, '-TokenKey', "`"$TokenKey`""
    }
})

(Find-El 'CurseBtn').Add_Click({ Start-Process 'https://www.curseforge.com/wow/addons/spoken-players-chat-tts' })
(Find-El 'LexiconBtn').Add_Click({
    $lex = Join-Path $AppRoot 'server\lexicon.txt'
    if (-not (Test-Path -LiteralPath $lex)) { $lex = Join-Path (Split-Path $Here -Parent) 'server\lexicon.txt' }
    if (Test-Path -LiteralPath $lex) { Start-Process notepad.exe "`"$lex`"" }
})
(Find-El 'ToolConsoleBtn').Add_Click({
    $cmd = Join-Path $AppRoot 'Test Kafka Voice.cmd'
    if (-not (Test-Path -LiteralPath $cmd)) { $cmd = Join-Path $Here 'Test Kafka Voice.cmd' }
    if (Test-Path -LiteralPath $cmd) { Start-Process -FilePath 'cmd.exe' -ArgumentList '/d', '/c', "`"$cmd`"" -WorkingDirectory (Split-Path $cmd -Parent) }
})
(Find-El 'ToolDoctorBtn').Add_Click({
    $cmd = Join-Path $AppRoot 'Kafka Doctor.cmd'
    if (-not (Test-Path -LiteralPath $cmd)) { $cmd = Join-Path $Here 'Kafka Doctor.cmd' }
    if (Test-Path -LiteralPath $cmd) { Start-Process -FilePath 'cmd.exe' -ArgumentList '/d', '/c', "`"$cmd`"" -WorkingDirectory (Split-Path $cmd -Parent) }
})
(Find-El 'ToolLogsBtn').Add_Click({
    New-Item -ItemType Directory -Force -Path $LogDir | Out-Null
    Start-Process explorer.exe "`"$LogDir`""
})
(Find-El 'ToolSimBtn').Add_Click({
    $sim = Join-Path $AppRoot 'simulate-wow.ps1'
    if (-not (Test-Path -LiteralPath $sim)) { $sim = Join-Path $Here 'simulate-wow.ps1' }
    if (Test-Path -LiteralPath $sim) {
        Start-Process -FilePath (Join-Path $PSHOME 'powershell.exe') -ArgumentList '-NoExit', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$sim`"", '-Voice', "`"$VoiceName`""
    }
})

# ---- Kafka's voice level, for the threads round her (Set-HeroVoice) ----
# Windows' own level meter on the speech process's sound, so the threads move with what you hear: they stir while
# she works out what to say, then rise and fall with her words. Where there is no meter (no sound device, or an
# older Windows) the threads follow a speech-like flutter instead.
$script:SpeechMeterCode = @'
using System;
using System.Runtime.InteropServices;

namespace KafkaAudio
{
    [ComImport, Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IMMDeviceEnumerator
    {
        [PreserveSig] int EnumAudioEndpoints(int dataFlow, int stateMask, out IMMDeviceCollection devices);
        [PreserveSig] int GetDefaultAudioEndpoint(int dataFlow, int role, out IMMDevice device);
    }

    [ComImport, Guid("0BD7A1BE-7A1A-44DB-8397-CC5392387B5E"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IMMDeviceCollection
    {
        [PreserveSig] int GetCount(out uint count);
        [PreserveSig] int Item(uint index, out IMMDevice device);
    }

    [ComImport, Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IMMDevice
    {
        [PreserveSig] int Activate(ref Guid iid, int clsCtx, IntPtr activationParams, [MarshalAs(UnmanagedType.IUnknown)] out object iface);
    }

    [ComImport, Guid("77AA99A0-1BD6-484F-8BC7-2C654C9A9B6F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IAudioSessionManager2
    {
        [PreserveSig] int GetAudioSessionControl(IntPtr sessionGuid, int flags, out IntPtr control);
        [PreserveSig] int GetSimpleAudioVolume(IntPtr sessionGuid, int flags, out IntPtr volume);
        [PreserveSig] int GetSessionEnumerator(out IAudioSessionEnumerator sessions);
    }

    [ComImport, Guid("E2F5BB11-0570-40CA-ACDD-3AA01277DEE8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IAudioSessionEnumerator
    {
        [PreserveSig] int GetCount(out int count);
        [PreserveSig] int GetSession(int index, [MarshalAs(UnmanagedType.IUnknown)] out object session);
    }

    [ComImport, Guid("BFB7FF88-7239-4FC9-8FA2-07C950BE9C6D"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IAudioSessionControl2
    {
        [PreserveSig] int GetState(out int state);
        [PreserveSig] int GetDisplayName(out IntPtr name);
        [PreserveSig] int SetDisplayName(IntPtr name, IntPtr context);
        [PreserveSig] int GetIconPath(out IntPtr path);
        [PreserveSig] int SetIconPath(IntPtr path, IntPtr context);
        [PreserveSig] int GetGroupingParam(out Guid param);
        [PreserveSig] int SetGroupingParam(IntPtr param, IntPtr context);
        [PreserveSig] int RegisterAudioSessionNotification(IntPtr client);
        [PreserveSig] int UnregisterAudioSessionNotification(IntPtr client);
        [PreserveSig] int GetSessionIdentifier(out IntPtr id);
        [PreserveSig] int GetSessionInstanceIdentifier(out IntPtr id);
        [PreserveSig] int GetProcessId(out uint pid);
    }

    [ComImport, Guid("C02216F6-8C67-4B5B-9D00-D008E73E0064"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IAudioMeterInformation
    {
        [PreserveSig] int GetPeakValue(out float peak);
    }

    [ComImport, Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")]
    class MMDeviceEnumeratorCom { }

    public static class Meter
    {
        static IAudioMeterInformation found;      // the speech process's own sound
        static IAudioMeterInformation speakers;   // all sound on the default speakers, until hers is found
        static int foundPid = -1;
        static int lookups;
        static bool broken;
        public static string LastError = "";

        // The loudest sample just played (0..1): by the process once Windows lists its sound, by the speakers
        // until then (0 while nothing plays); -1 when there is no meter
        public static float Peak(int pid)
        {
            try
            {
                if (pid != foundPid) { Forget(); foundPid = pid; lookups = 0; broken = false; }
                if (broken) return -1f;
                // Her sound appears only once the voice has been made: look for it every third call until then
                if (found == null && lookups++ % 3 == 0) found = Find(pid);
                IAudioMeterInformation meter = found != null ? found : speakers;
                if (meter == null) return 0f;
                float peak;
                if (meter.GetPeakValue(out peak) != 0)
                {
                    if (meter == found) { Release(found); found = null; }
                    return 0f;
                }
                return Math.Max(0f, Math.Min(1f, peak));
            }
            catch (Exception e)
            {
                LastError = e.Message;
                broken = true;
                Forget();
                return -1f;
            }
        }

        static void Release(object o)
        {
            if (o != null && Marshal.IsComObject(o)) { try { Marshal.ReleaseComObject(o); } catch { } }
        }

        static void Forget()
        {
            Release(found);
            Release(speakers);
            found = null;
            speakers = null;
        }

        static IAudioMeterInformation Find(int pid)
        {
            IMMDeviceEnumerator devices = null;
            IMMDeviceCollection outputs = null;
            try
            {
                devices = (IMMDeviceEnumerator)new MMDeviceEnumeratorCom();
                if (speakers == null)
                {
                    IMMDevice main;
                    if (devices.GetDefaultAudioEndpoint(0, 1, out main) == 0 && main != null)
                    {
                        Guid meterId = typeof(IAudioMeterInformation).GUID;
                        object m;
                        if (main.Activate(ref meterId, 23, IntPtr.Zero, out m) == 0) speakers = m as IAudioMeterInformation;
                        Release(main);
                    }
                }
                Marshal.ThrowExceptionForHR(devices.EnumAudioEndpoints(0, 1, out outputs));
                uint count;
                Marshal.ThrowExceptionForHR(outputs.GetCount(out count));
                if (count == 0) throw new InvalidOperationException("no sound output device");
                Guid iid = typeof(IAudioSessionManager2).GUID;
                for (uint d = 0; d < count; d++)
                {
                    IMMDevice device = null;
                    object activated = null;
                    IAudioSessionEnumerator sessions = null;
                    try
                    {
                        if (outputs.Item(d, out device) != 0 || device == null) continue;
                        if (device.Activate(ref iid, 23, IntPtr.Zero, out activated) != 0 || activated == null) continue;
                        if (((IAudioSessionManager2)activated).GetSessionEnumerator(out sessions) != 0 || sessions == null) continue;
                        int n;
                        if (sessions.GetCount(out n) != 0) continue;
                        for (int i = 0; i < n; i++)
                        {
                            object session;
                            if (sessions.GetSession(i, out session) != 0 || session == null) continue;
                            IAudioSessionControl2 control = session as IAudioSessionControl2;
                            uint owner;
                            if (control != null && control.GetProcessId(out owner) == 0 && owner == (uint)pid)
                            {
                                IAudioMeterInformation meter = session as IAudioMeterInformation;
                                if (meter != null) return meter;   // kept until Forget
                            }
                            Release(session);
                        }
                    }
                    finally
                    {
                        Release(sessions);
                        Release(activated);
                        Release(device);
                    }
                }
                return null;
            }
            finally
            {
                Release(outputs);
                Release(devices);
            }
        }
    }
}
'@
# The meter is built off the window's thread as Voice Studio opens (a C# build takes a second or so, which would
# freeze the window the moment she starts to speak). The built type is visible here too: one .NET AppDomain.
$script:speechMeter = $null   # $null: being built; $true: ready; $false: could not be built
$script:speechMeterError = ''
$script:speechMeterBuild = $null
$script:speechMeterAsync = $null
try {
    if ('KafkaAudio.Meter' -as [type]) { $script:speechMeter = $true } else {
        $script:speechMeterBuild = [PowerShell]::Create()
        [void]$script:speechMeterBuild.AddScript('param($code) Add-Type -TypeDefinition $code -ErrorAction Stop').AddArgument($script:SpeechMeterCode)
        $script:speechMeterAsync = $script:speechMeterBuild.BeginInvoke()
    }
} catch {
    $script:speechMeter = $false
    $script:speechMeterError = $_.Exception.Message
}

function Test-SpeechMeter {
    # Whether the meter is ready (until it is, the threads follow the flutter); notes how its build went
    if ($null -ne $script:speechMeter) { return $script:speechMeter }
    if (-not $script:speechMeterAsync.IsCompleted) { return $false }
    try {
        [void]$script:speechMeterBuild.EndInvoke($script:speechMeterAsync)
        $script:speechMeter = [bool]('KafkaAudio.Meter' -as [type])
        if (-not $script:speechMeter) { $script:speechMeterError = 'the build ended without the meter' }
    } catch {
        $script:speechMeter = $false
        $script:speechMeterError = $_.Exception.Message
    }
    try { $script:speechMeterBuild.Dispose() } catch { }
    return $script:speechMeter
}

function Get-SpeechPeak([int]$ProcessId) {
    # -1 when there is no meter (yet), else the loudest sample just played (0..1)
    if (-not (Test-SpeechMeter)) { return -1.0 }
    return [double][KafkaAudio.Meter]::Peak($ProcessId)
}

function Get-SpeechLevel([bool]$Speaking) {
    # 0 (silent) to 1 (loud), for Set-HeroVoice
    if ($PreviewVoice -ge 0) { return $PreviewVoice }
    if (-not $Speaking) { return 0.0 }
    $t = $script:tickCount
    $peak = Get-SpeechPeak $script:speakProc.Id
    if ($peak -ge 0) {
        if ($peak -lt 0.004) { return 0.1 + 0.05 * [Math]::Sin($t * 0.2) }   # still working out what to say
        return [Math]::Min(1.0, [Math]::Sqrt($peak) * 1.2)
    }
    return 0.45 + 0.3 * [Math]::Abs([Math]::Sin($t * 0.9)) * [Math]::Abs([Math]::Sin($t * 0.37 + 1.1))
}
if ($env:KAFKA_UI_SHOT -and $PreviewVoice -ge 0) {
    # CI shots: wait for the meter's build and read it once (a machine with no sound device reads -1)
    if ($script:speechMeterAsync) { try { [void]$script:speechMeterAsync.AsyncWaitHandle.WaitOne(90000) } catch { } }
    if (Test-SpeechMeter) {
        $shotPeak = Get-SpeechPeak $PID
        [Console]::Out.WriteLine('ui-info: speech meter ready')
        [Console]::Out.WriteLine("ui-info: speech meter reads $shotPeak $([KafkaAudio.Meter]::LastError)")
    } else {
        [Console]::Out.WriteLine("ui-warn: speech meter: $($script:speechMeterError)")
    }
}

# ---- Live Motion Timer (Equalizer, Pulsing Blue/Purple Kafka Rings, True Sliced VHS Glitch TJX Logo) ----
$startUtc = Get-Date
$script:tickCount = 0
$rng = New-Object System.Random
$logoCyanEl = Find-El 'LogoCyan'
$logoMagEl  = Find-El 'LogoMag'
$logoTearEl = Find-El 'LogoTear'

$animTimer = New-Object Windows.Threading.DispatcherTimer
$animTimer.Interval = [TimeSpan]::FromMilliseconds(65)
$animTimer.Add_Tick({
    $script:tickCount++
    $isSpeaking = ($null -ne $script:speakProc -and -not $script:speakProc.HasExited)

    # Kafka's threads, the portrait glow and the equalizer are calm at rest and follow her voice while she speaks
    $voiceLevel = 0.0
    try { $voiceLevel = Get-SpeechLevel $isSpeaking } catch { }
    try { Set-HeroVoice $voiceLevel } catch { }
    $pulse = 0.5 + 0.5 * [Math]::Sin($script:tickCount * 0.16)
    if ($isSpeaking) {
        (Find-El 'AvatarGlow').Opacity     = 0.8 + 0.2 * $voiceLevel
    } else {
        (Find-El 'AvatarGlow').Opacity     = 0.74 + 0.06 * $pulse
    }

    for ($i = 0; $i -lt $eqBars.Count; $i++) {
        if ($isSpeaking) {
            $eqBars[$i].Height = 3 + (3 + 15 * $voiceLevel) * (0.5 + 0.5 * $rng.NextDouble())
            $eqBars[$i].Opacity = 1.0
        } elseif ($script:currentColour -eq 'green' -or $script:currentColour -eq 'amber') {
            # At rest: a low, slow ripple
            $eqBars[$i].Height = 4.0 + 1.5 * (0.5 + 0.5 * [Math]::Sin(($script:tickCount * 0.08) + ($i * 0.58)))
            $eqBars[$i].Opacity = 0.7
        } else {
            $eqBars[$i].Height = 3.0
            $eqBars[$i].Opacity = 0.26
        }
    }

    if ($script:savedBadgeTicks -gt 0) {
        $script:savedBadgeTicks--
        if ($script:savedBadgeTicks -eq 0) { (Find-El 'NameSavedBadge').Visibility = 'Collapsed' }
    }
    if ($script:copySpTicks -gt 0) {
        $script:copySpTicks--
        if ($script:copySpTicks -eq 0) { (Find-El 'CopySpLabel').Text = 'COPY /sp' }
    }

    if ($script:speakProc -and $script:speakProc.HasExited -and $script:activeReplyTag) {
        $secs = [Math]::Round(((Get-Date) - $script:speakStartedAt).TotalSeconds, 1)
        $script:activeReplyTag.Text = "$($script:activeReplyTag.Tag)  $([char]0x00B7)  spoken in $($secs)s"
        $script:activeReplyTag = $null
        (Find-El 'StopSpeakBtn').IsEnabled = $false
        (Find-El 'SpeakFeedback').Text = "Spoken in $($secs)s"
        Set-ThemeBrush (Find-El 'SpeakFeedback') 'Ink' 'ThemeOk'
        Update-LiveStatus
    }

    # True Multi-Slice VHS Chromatic Glitch Burst on BY TJX Chrome Logo (matches tutorial.html!)
    $phase = $script:tickCount % 58
    if ($phase -eq 51) {
        $logoCyanEl.Clip = New-Object Windows.Media.RectangleGeometry (New-Object Windows.Rect(0, 4, 134, 22))
        $logoMagEl.Clip  = New-Object Windows.Media.RectangleGeometry (New-Object Windows.Rect(0, 28, 134, 24))
        $logoTearEl.Clip = New-Object Windows.Media.RectangleGeometry (New-Object Windows.Rect(0, 18, 134, 11))
        $logoCyanEl.Opacity = 0.92; (Find-El 'LogoCyanTx').X = -8; (Find-El 'LogoCyanTx').Y = -1; (Find-El 'LogoCyanSkew').AngleX = -5
        $logoMagEl.Opacity  = 0.92; (Find-El 'LogoMagTx').X  = 8;  (Find-El 'LogoMagTx').Y  = 1;  (Find-El 'LogoMagSkew').AngleX  = 4
        $logoTearEl.Opacity = 0.85; (Find-El 'LogoTearTx').X = 10
        (Find-El 'LogoBaseTx').X = -2; (Find-El 'LogoBaseSkew').AngleX = -4
    } elseif ($phase -eq 52) {
        $logoCyanEl.Clip = New-Object Windows.Media.RectangleGeometry (New-Object Windows.Rect(0, 24, 134, 22))
        $logoMagEl.Clip  = New-Object Windows.Media.RectangleGeometry (New-Object Windows.Rect(0, 6, 134, 24))
        $logoTearEl.Clip = New-Object Windows.Media.RectangleGeometry (New-Object Windows.Rect(0, 36, 134, 10))
        $logoCyanEl.Opacity = 0.88; (Find-El 'LogoCyanTx').X = 7;  (Find-El 'LogoCyanTx').Y = 1;  (Find-El 'LogoCyanSkew').AngleX = 4
        $logoMagEl.Opacity  = 0.88; (Find-El 'LogoMagTx').X  = -7; (Find-El 'LogoMagTx').Y  = -1; (Find-El 'LogoMagSkew').AngleX  = -4
        $logoTearEl.Opacity = 0.78; (Find-El 'LogoTearTx').X = -9
        (Find-El 'LogoBaseTx').X = 3; (Find-El 'LogoBaseSkew').AngleX = 3
    } elseif ($phase -eq 53) {
        $logoCyanEl.Clip = New-Object Windows.Media.RectangleGeometry (New-Object Windows.Rect(0, 12, 134, 30))
        $logoMagEl.Clip  = New-Object Windows.Media.RectangleGeometry (New-Object Windows.Rect(0, 16, 134, 26))
        $logoCyanEl.Opacity = 0.65; (Find-El 'LogoCyanTx').X = -5; (Find-El 'LogoCyanSkew').AngleX = 0
        $logoMagEl.Opacity  = 0.65; (Find-El 'LogoMagTx').X  = 5;  (Find-El 'LogoMagSkew').AngleX  = 0
        $logoTearEl.Opacity = 0
        (Find-El 'LogoBaseTx').X = -1; (Find-El 'LogoBaseSkew').AngleX = 0
    } elseif ($phase -eq 54) {
        $logoCyanEl.Opacity = 0; $logoMagEl.Opacity = 0; $logoTearEl.Opacity = 0
        (Find-El 'LogoBaseTx').X = 0; (Find-El 'LogoBaseSkew').AngleX = 0
    }
})
# Runs only while the window can be seen (Suspend-Hero / Resume-Hero in the HERO block)
Add-HeroTimer $animTimer

# ---- Updates from GitHub Releases ----
# A check is a background download that a timer looks at from this (the window's) thread: a .NET event
# handler would run script on another thread, which PowerShell cannot do. Only kit-* releases with kit.json
# uploaded count, and versions read as Alpha 0.x.y (common.ps1: Select-KitUpdate, Format-KitVersion).
$script:dismissedUpdateTag = ''
$script:availableUpdateTag = ''
$script:updateTask = $null
$script:updateClient = $null
$script:manualUpdateCheck = $false
$script:updateStarted = [DateTime]::MinValue

function Get-StudioKitTag {
    $tag = Get-InstalledKitTag @($AppRoot, $Here, (Split-Path $Here -Parent))
    if (-not $tag -and $PreviewState -ne 'auto') { $tag = 'kit-v11' }   # previews and CI shots
    return $tag
}

function Get-UpdateChannel {
    $ch = Get-RegValue 'HKCU:\SOFTWARE\KafkaTTS' 'UpdateChannel'
    if ($ch -and "$ch".Trim().ToLower() -in @('alpha', 'stable')) { return "$ch".Trim().ToLower() }
    return 'alpha'
}

function Update-StudioVersionLabel {
    $name = Format-KitVersion (Get-StudioKitTag)
    (Find-El 'StudioVersionLabel').Text = if ($name) { "VOICE STUDIO  $([char]0x00B7)  $($name.ToUpper())" } else { 'VOICE STUDIO' }
}

function Set-UpdateChannel([string]$ch) {
    $norm = if ($ch -and $ch.Trim().ToLower() -eq 'stable') { 'stable' } else { 'alpha' }
    try {
        if (-not (Test-Path 'HKCU:\SOFTWARE\KafkaTTS')) { New-Item -Path 'HKCU:\SOFTWARE\KafkaTTS' -Force | Out-Null }
        Set-ItemProperty -Path 'HKCU:\SOFTWARE\KafkaTTS' -Name 'UpdateChannel' -Value $norm
    } catch { }
    (Find-El 'UpdateChannelBtn').Content = $norm.ToUpper()
    (Find-El 'UpdateCheckBtn').ToolTip = "Check for updates ($norm channel)"
    return $norm
}

function Show-UpdateBanner([string]$State, [string]$Title, [string]$Desc) {
    # $State: checking, ready, current or failed
    $tone = switch ($State) { 'ready' { 'ThemeOk' } 'failed' { 'ThemeWarn' } default { 'ThemeAccent' } }
    (Find-El 'UpdateBannerTitle').Text = $Title
    (Find-El 'UpdateBannerTitle').Foreground = $window.Resources[$tone]
    (Find-El 'UpdateBannerDot').Fill = $window.Resources[$tone]
    (Find-El 'UpdateBanner').BorderBrush = if ($State -in 'ready', 'failed') { $window.Resources[$tone] } else { $window.Resources['ThemeEdge'] }
    (Find-El 'UpdateBannerDesc').Text = $Desc
    (Find-El 'UpdateNowBtn').Visibility = if ($State -eq 'ready') { 'Visible' } else { 'Collapsed' }
    (Find-El 'UpdateBanner').Visibility = 'Visible'
}

function Stop-UpdateDownload {
    $updatePoll.Stop()
    try { if ($script:updateClient) { $script:updateClient.CancelAsync(); $script:updateClient.Dispose() } } catch { }
    $script:updateClient = $null
    $script:updateTask = $null
}

function Complete-UpdateCheck([string]$Json) {
    # $Json: GitHub's releases list, or '' when it could not be had.
    $wasManual = $script:manualUpdateCheck
    $script:manualUpdateCheck = $false
    $ch = $script:updateChannel
    $dot = [char]0x00B7
    $have = Get-StudioKitTag
    $haveName = Format-KitVersion $have
    Update-StudioVersionLabel
    $best = $null
    if ($Json) {
        try { $best = Select-KitUpdate $Json $have $ch } catch {
            if ($env:KAFKA_UI_SHOT) { [Console]::Out.WriteLine("ui-warn: update check: $($_.Exception.Message)") }
            $Json = ''
        }
    }
    if (-not $Json) {
        if ($wasManual) { Show-UpdateBanner 'failed' 'UPDATE CHECK FAILED' 'Could not read GitHub Releases just now. Try again in a moment.' }
        return
    }
    if ($best) {
        $tag = "$($best.tag_name)"
        $name = Format-KitVersion $tag
        if (-not $name) { $name = $tag }
        $script:availableUpdateTag = $tag
        (Find-El 'UpdateBtnDot').Visibility = 'Visible'
        (Find-El 'UpdateCheckBtn').ToolTip = "Update ready: $name (click to see it)"
        if ($env:KAFKA_UI_SHOT) { [Console]::Out.WriteLine("ui-info: update ready $tag") }
        if ($wasManual -or $tag -ne $script:dismissedUpdateTag) {
            $from = if ($haveName) { "You have $haveName. " } else { '' }
            Show-UpdateBanner 'ready' "UPDATE READY  $dot  $($name.ToUpper())" "$($from)A fast update from the $ch channel keeps your voice model and settings."
        }
    } else {
        $script:availableUpdateTag = ''
        (Find-El 'UpdateBtnDot').Visibility = 'Collapsed'
        (Find-El 'UpdateCheckBtn').ToolTip = "Check for updates ($ch channel)"
        if ($wasManual) {
            $label = if ($haveName) { $haveName.ToUpper() } else { 'NEWEST' }
            Show-UpdateBanner 'current' "UP TO DATE  $dot  $label" "Nothing newer is ready on the $ch channel."
        }
    }
}

$updatePoll = New-Object Windows.Threading.DispatcherTimer
$updatePoll.Interval = [TimeSpan]::FromMilliseconds(400)
$updatePoll.Add_Tick({
    $t = $script:updateTask
    if (-not $t) { $updatePoll.Stop(); return }
    if (-not $t.IsCompleted) {
        if (([DateTime]::Now - $script:updateStarted).TotalSeconds -gt 45) { Stop-UpdateDownload; Complete-UpdateCheck '' }
        return
    }
    $json = if ("$($t.Status)" -eq 'RanToCompletion') { "$($t.Result)" } else { '' }
    Stop-UpdateDownload
    Complete-UpdateCheck $json
})

function Start-UpdateCheck([switch]$Manual) {
    # On its own (at start and every 30 minutes) only in real use: not in previews or CI shots, unless a shot
    # hands in a releases list (KAFKA_UI_RELEASES, a JSON file).
    if (-not $Manual -and -not $env:KAFKA_UI_RELEASES -and ($PreviewState -ne 'auto' -or $env:KAFKA_UI_SHOT)) { return }
    $script:updateChannel = Get-UpdateChannel
    (Find-El 'UpdateChannelBtn').Content = $script:updateChannel.ToUpper()
    if ($Manual) {
        $script:manualUpdateCheck = $true
        $script:dismissedUpdateTag = ''
        Show-UpdateBanner 'checking' "CHECKING FOR UPDATES  $([char]0x00B7)  $($script:updateChannel.ToUpper()) CHANNEL" 'Asking GitHub Releases for the newest kit...'
    }
    if ($script:updateTask) {
        if (([DateTime]::Now - $script:updateStarted).TotalSeconds -lt 45) { return }   # its answer shows the banner
        Stop-UpdateDownload
    }
    if ($env:KAFKA_UI_RELEASES) {
        $json = ''
        try { $json = [IO.File]::ReadAllText($env:KAFKA_UI_RELEASES) } catch { }
        Complete-UpdateCheck $json
        return
    }
    try {
        [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
        $wc = New-Object Net.WebClient
        $wc.Encoding = [Text.Encoding]::UTF8
        $wc.Headers.Add('User-Agent', 'True-Kafka-TTS-Helper')
        $wc.Headers.Add('Accept', 'application/vnd.github+json')
        $script:updateClient = $wc
        $script:updateStarted = [DateTime]::Now
        $script:updateTask = $wc.DownloadStringTaskAsync('https://api.github.com/repos/T-J-X/True-Kafka-TTS/releases?per_page=50')
        $updatePoll.Start()
    } catch {
        Stop-UpdateDownload
        Complete-UpdateCheck ''
    }
}

$script:updateChannel = Get-UpdateChannel
(Find-El 'UpdateChannelBtn').Content = $script:updateChannel.ToUpper()
(Find-El 'UpdateCheckBtn').ToolTip = "Check for updates ($($script:updateChannel) channel)"
Update-StudioVersionLabel
# An update installed while this window was open (or the version changing under it) shows on return to it
$window.Add_Activated({ Update-StudioVersionLabel })

(Find-El 'UpdateCheckBtn').Add_Click({ Start-UpdateCheck -Manual })
(Find-El 'UpdateChannelBtn').Add_Click({
    $next = if ((Get-UpdateChannel) -eq 'alpha') { 'stable' } else { 'alpha' }
    $script:updateChannel = Set-UpdateChannel $next
    Start-UpdateCheck -Manual
})
(Find-El 'UpdateNowBtn').Add_Click({
    $ch = Get-UpdateChannel
    # KAFKA_KIT_PAUSE: after a stop the window waits for Enter, so what went wrong can be read
    $cmd = "`$env:KAFKA_UPDATE_CHANNEL='$ch'; `$env:KAFKA_KIT_PAUSE='1'; irm https://raw.githubusercontent.com/T-J-X/True-Kafka-TTS/main/get-kafka.ps1 | iex"
    Start-Process -FilePath (Join-Path $PSHOME 'powershell.exe') -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-Command', $cmd
})
(Find-El 'DismissUpdateBtn').Add_Click({
    $script:dismissedUpdateTag = $script:availableUpdateTag
    (Find-El 'UpdateBanner').Visibility = 'Collapsed'
})

$updateTimer = New-Object Windows.Threading.DispatcherTimer
$updateTimer.Interval = [TimeSpan]::FromMinutes(30)
$updateTimer.Add_Tick({ Start-UpdateCheck })
$updateTimer.Start()

# ---- Live Health Poll Timer ----
$pollTimer = New-Object Windows.Threading.DispatcherTimer
$pollTimer.Interval = [TimeSpan]::FromMilliseconds(3500)
$pollTimer.Add_Tick({ Update-LiveStatus })
$pollTimer.Start()

# APP:BEGIN
# ---- One app: the window and its tray icon --------------------------------------------------------------------
# Koaxia TTS is one app, like any tray app: X (and Alt+F4) hides the window to the tray; the tray icon opens it
# (click) or its menu (right-click); Quit in that menu ends the app AND stops the server it started (supervisor,
# model worker, Piper), leaving app-quit.flag so that nothing starts the voice again until the app is opened
# (common.ps1). Opening the app starts the server when it is not running, and starts it again if it stops.
# The menu is a small window of the app's own (the kit's ghost buttons: they show where the pointer is, in dark
# and light Windows alike), not the native popup menu, which could show no hover highlight.
$script:appQuitting = $false
$script:trayIcon = $null
$script:trayMenu = $null
$script:trayParts = @{}
$script:trayImages = @{}
$script:trayShownColour = ''
$script:trayHintShown = $false
$script:serverStartedAt = [DateTime]::MinValue
$script:serverDownSince = $null
$script:showEvent = $null
$script:exitEvent = $null
$appEventTimer = $null
# The server is the app's to start only in real use (not in previews and screenshot runs)
$script:appOwnsServer = ($PreviewState -eq 'auto') -and -not $env:KAFKA_UI_SHOT

function Write-AppLog([string]$Text) {
    try {
        $dir = Join-Path $env:LOCALAPPDATA 'KafkaTTS'
        if (-not (Test-Path -LiteralPath $dir)) { New-Item -ItemType Directory -Force -Path $dir | Out-Null }
        $path = Join-Path $dir 'app.log'
        if ((Test-Path -LiteralPath $path) -and (Get-Item -LiteralPath $path).Length -gt 200000) {
            Move-Item -LiteralPath $path "$path.1" -Force
        }
        [IO.File]::AppendAllText($path, "$((Get-Date).ToString('yyyy-MM-dd HH:mm:ss')) $Text`r`n")
    } catch { }
}

function Start-AppServer([string]$Why) {
    $script:serverStartedAt = Get-Date
    $script:serverDownSince = $null
    try {
        $how = Start-KafkaServerDirect -TokenKey $TokenKey
        Write-AppLog "starting the server ($Why): $(if ($how) { $how } else { 'nothing could start it' })"
    } catch {
        Write-AppLog "starting the server ($Why) failed: $($_.Exception.Message)"
    }
}

function Show-AppWindow {
    if ($script:trayMenu) { $script:trayMenu.Hide() }
    if (-not $window.IsVisible) { $window.Show() }
    if ($window.WindowState -eq [Windows.WindowState]::Minimized) { $window.WindowState = [Windows.WindowState]::Normal }
    [void]$window.Activate()
    # Over a full-screen game too: up for a moment, then back to an ordinary window
    $window.Topmost = $true
    $window.Topmost = $false
}

function Hide-AppWindow {
    Stop-ActiveSpeech
    $window.Hide()
    if ($script:trayIcon -and -not $script:trayHintShown -and -not (Get-RegValue 'HKCU:\SOFTWARE\KafkaTTS' 'TrayHintShown')) {
        $script:trayHintShown = $true
        try {
            $script:trayIcon.ShowBalloonTip(6000, 'Koaxia TTS is still running',
                "Kafka's voice keeps working in WoW. Click the tray icon to open the app; right-click it to quit.",
                [Windows.Forms.ToolTipIcon]::None)
            if (-not (Test-Path 'HKCU:\SOFTWARE\KafkaTTS')) { New-Item -Path 'HKCU:\SOFTWARE\KafkaTTS' -Force | Out-Null }
            Set-ItemProperty -Path 'HKCU:\SOFTWARE\KafkaTTS' -Name 'TrayHintShown' -Value 1
        } catch { }
    }
}

function Get-TrayImage([string]$Colour) {
    # The tray icon from the ring pictures (green, amber, red, grey), 32 px; the app icon when one is missing
    if ($script:trayImages.ContainsKey($Colour)) { return $script:trayImages[$Colour] }
    $img = $null
    try {
        $png = Join-Path $Assets "kafka_ring_$Colour.png"
        if (Test-Path -LiteralPath $png) {
            $src = New-Object Drawing.Bitmap($png)
            $small = New-Object Drawing.Bitmap($src, 32, 32)
            $src.Dispose()
            $img = [Drawing.Icon]::FromHandle($small.GetHicon())
        } else {
            $ico = Join-Path $Assets 'kafka_app.ico'
            if (Test-Path -LiteralPath $ico) { $img = New-Object Drawing.Icon($ico, 32, 32) }
        }
    } catch { }
    $script:trayImages[$Colour] = $img
    return $img
}

function Get-TrayTip {
    # Windows takes at most 63 characters here (more throws)
    $state = switch ($script:currentColour) {
        'green' { 'Kafka is ready' }
        'amber' { if ("$($script:lastHealth.state)" -eq 'idle') { 'Kafka is resting, VRAM free' } else { "Kafka's Piper backup speaks" } }
        'red'   { if ($null -eq $script:lastHealth) { 'the TTS server is off' } else { 'the voice has a problem' } }
        default { 'checking' }
    }
    $tip = "Koaxia TTS: $state"
    if ($tip.Length -gt 63) { $tip = $tip.Substring(0, 63) }
    return $tip
}

function Update-TrayState {
    # Every health poll: the icon's colour and tip, and the server kept running while the app is open
    if ($script:trayIcon) {
        $colour = if ($script:currentColour -in 'green', 'amber', 'red') { $script:currentColour } else { 'grey' }
        if ($colour -ne $script:trayShownColour) {
            $img = Get-TrayImage $colour
            if ($img) { $script:trayIcon.Icon = $img; $script:trayShownColour = $colour }
        }
        $script:trayIcon.Text = Get-TrayTip
    }
    if (-not $script:appOwnsServer -or $script:appQuitting) { return }
    if ($null -ne $script:lastHealth) { $script:serverDownSince = $null; return }
    if (-not $script:serverDownSince) { $script:serverDownSince = Get-Date }
    # Down for 20 s, and not started in the last 5 minutes (a server takes a while to listen, and one that will
    # not start is not started over and over): start it again
    if (((Get-Date) - $script:serverDownSince).TotalSeconds -ge 20 -and ((Get-Date) - $script:serverStartedAt).TotalMinutes -ge 5) {
        Start-AppServer 'it was not running'
    }
}

function Invoke-TrayUnload {
    # Free VRAM now: the server lets the model go (Piper speaks the next line while it loads again)
    try {
        $req = [Net.WebRequest]::Create("http://127.0.0.1:$Port/unload")
        $req.Method = 'POST'
        $req.ContentType = 'application/json'
        $req.Timeout = 15000   # the server waits up to 10 s for the model's process to end
        $bytes = [Text.Encoding]::UTF8.GetBytes('{}')
        $req.ContentLength = $bytes.Length
        $rs = $req.GetRequestStream()
        try { $rs.Write($bytes, 0, $bytes.Length) } finally { $rs.Close() }
        $req.GetResponse().Close()
        Write-AppLog 'freed the model from VRAM (tray menu)'
    } catch {
        Write-AppLog "freeing VRAM failed: $($_.Exception.Message)"
    }
}

function Confirm-QuitWhileWow {
    # One question, with "Don't ask again": quitting while WoW runs leaves WoW on its backup voice
    $dlg = New-Object Windows.Window
    $dlg.Title = 'Quit Koaxia TTS'
    $dlg.WindowStyle = [Windows.WindowStyle]::None
    $dlg.AllowsTransparency = $true
    $dlg.Background = [Windows.Media.Brushes]::Transparent
    $dlg.ResizeMode = [Windows.ResizeMode]::NoResize
    $dlg.SizeToContent = [Windows.SizeToContent]::WidthAndHeight
    $dlg.WindowStartupLocation = [Windows.WindowStartupLocation]::CenterScreen
    $dlg.Topmost = $true
    $dlg.FontFamily = $window.FontFamily
    if ($window.IsVisible) { $dlg.Owner = $window; $dlg.WindowStartupLocation = [Windows.WindowStartupLocation]::CenterOwner }
    $card = New-Object Windows.Controls.Border
    $card.Width = 420
    $card.CornerRadius = New-Object Windows.CornerRadius(16)
    $card.Background = Brush '#F2121726'
    $card.BorderBrush = $window.Resources['KHairline']
    $card.BorderThickness = New-Object Windows.Thickness(1)
    $card.Padding = New-Object Windows.Thickness(22, 20, 22, 18)
    $stack = New-Object Windows.Controls.StackPanel
    $title = New-Object Windows.Controls.TextBlock
    $title.Text = 'World of Warcraft is running'
    $title.Style = $window.Resources['KTextHeading']
    $body = New-Object Windows.Controls.TextBlock
    $body.Text = "Quitting Koaxia TTS stops Kafka's voice. WoW speaks with the backup Windows voice until you open Koaxia TTS again."
    $body.Style = $window.Resources['KTextBody']
    $body.TextWrapping = [Windows.TextWrapping]::Wrap
    $body.Margin = New-Object Windows.Thickness(0, 8, 0, 12)
    $ask = New-Object Windows.Controls.CheckBox
    $ask.Content = "Don't ask again"
    $ask.Style = $window.Resources['KCheck']
    $row = New-Object Windows.Controls.StackPanel
    $row.Orientation = [Windows.Controls.Orientation]::Horizontal
    $row.HorizontalAlignment = [Windows.HorizontalAlignment]::Right
    $row.Margin = New-Object Windows.Thickness(0, 16, 0, 0)
    $keep = New-Object Windows.Controls.Button
    $keep.Content = 'Keep running'
    $keep.Style = $window.Resources['KBtnGhost']
    $keep.IsCancel = $true
    $keep.Margin = New-Object Windows.Thickness(0, 0, 8, 0)
    $quit = New-Object Windows.Controls.Button
    $quit.Content = 'Quit'
    $quit.Style = $window.Resources['KBtnPrimary']
    $quit.IsDefault = $true
    # The answer goes to the button's own window ($this: no reliance on this function's variables in a handler)
    $keep.Add_Click({ [Windows.Window]::GetWindow($this).DialogResult = $false })
    $quit.Add_Click({ [Windows.Window]::GetWindow($this).DialogResult = $true })
    [void]$row.Children.Add($keep)
    [void]$row.Children.Add($quit)
    foreach ($el in $title, $body, $ask, $row) { [void]$stack.Children.Add($el) }
    $card.Child = $stack
    $dlg.Content = $card
    $dlg.Add_MouseLeftButtonDown({ try { $this.DragMove() } catch { } })
    $answer = [bool]$dlg.ShowDialog()
    if ($answer -and $ask.IsChecked) {
        try {
            if (-not (Test-Path 'HKCU:\SOFTWARE\KafkaTTS')) { New-Item -Path 'HKCU:\SOFTWARE\KafkaTTS' -Force | Out-Null }
            Set-ItemProperty -Path 'HKCU:\SOFTWARE\KafkaTTS' -Name 'QuitWithoutAsking' -Value 1
        } catch { }
    }
    return $answer
}

function Remove-TrayIcon {
    if ($script:trayMenu) { try { $script:trayMenu.Close() } catch { }; $script:trayMenu = $null }
    if ($script:trayIcon) {
        try { $script:trayIcon.Visible = $false; $script:trayIcon.Dispose() } catch { }
        $script:trayIcon = $null
    }
}

function Invoke-AppQuit {
    # Quit: the app and everything it started. Asks first while WoW runs (unless told not to).
    if ($script:trayMenu) { $script:trayMenu.Hide() }
    if ((Test-WowRunning) -and -not (Get-RegValue 'HKCU:\SOFTWARE\KafkaTTS' 'QuitWithoutAsking')) {
        if (-not (Confirm-QuitWhileWow)) { return }
    }
    $script:appQuitting = $true
    Write-AppLog 'quit: stopping the server, the model worker and Piper'
    Set-AppQuitFlag
    Remove-TrayIcon
    Stop-ActiveSpeech
    $window.Hide()
    try { Stop-KafkaServer } catch { Write-AppLog "quit: stopping the server: $($_.Exception.Message)" }
    $left = @(Get-KafkaServerProcesses)
    Write-AppLog "quit: done ($($left.Count) server processes left)"
    $window.Close()
}

function Exit-AppForUpdate {
    # The installer's exit event: close, leave the server to the installer, do not mark a quit
    Write-AppLog 'closing for the installer'
    $script:appQuitting = $true
    Remove-TrayIcon
    Stop-ActiveSpeech
    $window.Close()
}

function New-TrayMenuItem([string]$Text, [scriptblock]$OnClick, [bool]$Strong = $false) {
    $label = New-Object Windows.Controls.TextBlock
    $label.Text = $Text
    $label.Width = 204
    $label.TextAlignment = [Windows.TextAlignment]::Left
    if ($Strong) { $label.FontWeight = [Windows.FontWeights]::Bold } else { $label.FontWeight = [Windows.FontWeights]::SemiBold }
    $btn = New-Object Windows.Controls.Button
    $btn.Style = $window.Resources['KBtnGhost']
    $btn.Content = $label
    $btn.Width = 228
    $btn.Height = 30
    $btn.HorizontalAlignment = [Windows.HorizontalAlignment]::Left
    $btn.Tag = $OnClick
    # An error in an item would end the app's message loop: it goes to app.log instead
    $btn.Add_Click({ try { & $this.Tag } catch { Write-AppLog "tray menu: $($_.Exception.Message)" } })
    return $btn
}

function New-TrayRule {
    $rule = New-Object Windows.Controls.Border
    $rule.Height = 1
    $rule.Margin = New-Object Windows.Thickness(6, 6, 6, 6)
    $rule.Background = $window.Resources['KHairline']
    return $rule
}

function New-TrayMenu {
    $m = New-Object Windows.Window
    $m.Title = 'Koaxia TTS'
    $m.WindowStyle = [Windows.WindowStyle]::None
    $m.AllowsTransparency = $true
    $m.Background = [Windows.Media.Brushes]::Transparent
    $m.ResizeMode = [Windows.ResizeMode]::NoResize
    $m.SizeToContent = [Windows.SizeToContent]::WidthAndHeight
    $m.ShowInTaskbar = $false
    $m.Topmost = $true
    $m.FontFamily = $window.FontFamily
    $card = New-Object Windows.Controls.Border
    $card.CornerRadius = New-Object Windows.CornerRadius(14)
    $card.Background = Brush '#F2121726'
    $card.BorderBrush = $window.Resources['KHairline']
    $card.BorderThickness = New-Object Windows.Thickness(1)
    $card.Padding = New-Object Windows.Thickness(8)
    $card.Margin = New-Object Windows.Thickness(10)
    $shadow = New-Object Windows.Media.Effects.DropShadowEffect
    $shadow.BlurRadius = 18; $shadow.ShadowDepth = 3; $shadow.Opacity = 0.5; $shadow.Color = [Windows.Media.Colors]::Black
    $card.Effect = $shadow
    $stack = New-Object Windows.Controls.StackPanel

    $head = New-Object Windows.Controls.TextBlock
    $head.Style = $window.Resources['KTextLabel']
    $head.Margin = New-Object Windows.Thickness(12, 4, 12, 2)
    $status = New-Object Windows.Controls.StackPanel
    $status.Orientation = [Windows.Controls.Orientation]::Horizontal
    $status.Margin = New-Object Windows.Thickness(12, 2, 12, 0)
    $dot = New-Object Windows.Shapes.Ellipse
    $dot.Width = 7; $dot.Height = 7
    $dot.Margin = New-Object Windows.Thickness(0, 0, 8, 0)
    $dot.VerticalAlignment = [Windows.VerticalAlignment]::Center
    $line = New-Object Windows.Controls.TextBlock
    $line.Style = $window.Resources['KTextMeta']
    $line.MaxWidth = 196
    $line.TextTrimming = [Windows.TextTrimming]::CharacterEllipsis
    [void]$status.Children.Add($dot)
    [void]$status.Children.Add($line)
    [void]$stack.Children.Add($head)
    [void]$stack.Children.Add($status)
    [void]$stack.Children.Add((New-TrayRule))

    [void]$stack.Children.Add((New-TrayMenuItem 'Open Koaxia TTS' { Show-AppWindow } $true))
    [void]$stack.Children.Add((New-TrayMenuItem 'Test voice' {
        $script:trayMenu.Hide()
        $cmd = Join-Path $AppRoot 'Test Kafka Voice.cmd'
        if (Test-Path -LiteralPath $cmd) { Start-Process -FilePath 'cmd.exe' -ArgumentList '/d', '/c', "`"$cmd`"" -WorkingDirectory $AppRoot }
    }))
    $serverItem = New-TrayMenuItem 'Restart server' {
        $script:trayMenu.Hide()
        (Find-El 'RestartSrvBtn').RaiseEvent((New-Object Windows.RoutedEventArgs([Windows.Controls.Primitives.ButtonBase]::ClickEvent)))
        $script:serverStartedAt = Get-Date
    }
    [void]$stack.Children.Add($serverItem)
    [void]$stack.Children.Add((New-TrayMenuItem 'Free VRAM now' { $script:trayMenu.Hide(); Invoke-TrayUnload }))
    [void]$stack.Children.Add((New-TrayMenuItem 'Check for updates' { Show-AppWindow; Start-UpdateCheck -Manual }))
    [void]$stack.Children.Add((New-TrayMenuItem 'Run Kafka Doctor' {
        $script:trayMenu.Hide()
        $cmd = Join-Path $AppRoot 'Kafka Doctor.cmd'
        if (Test-Path -LiteralPath $cmd) { Start-Process -FilePath 'cmd.exe' -ArgumentList '/d', '/c', "`"$cmd`"" -WorkingDirectory $AppRoot }
    }))
    [void]$stack.Children.Add((New-TrayMenuItem 'Open logs folder' {
        $script:trayMenu.Hide()
        $logs = Join-Path $env:LOCALAPPDATA 'KafkaTTS'
        if (Test-Path -LiteralPath $logs) { Start-Process -FilePath (Join-Path $env:SystemRoot 'explorer.exe') -ArgumentList "`"$logs`"" }
    }))
    [void]$stack.Children.Add((New-TrayRule))
    [void]$stack.Children.Add((New-TrayMenuItem 'Quit Koaxia TTS' { Invoke-AppQuit }))

    $card.Child = $stack
    $m.Content = $card
    $m.Add_Deactivated({ $script:trayMenu.Hide() })
    $m.Add_PreviewKeyDown({
        param($sender, $e)
        if ($e.Key -eq [Windows.Input.Key]::Escape) { $e.Handled = $true; $script:trayMenu.Hide() }
    })
    $script:trayParts = @{ Head = $head; Dot = $dot; Line = $line; Server = $serverItem }
    return $m
}

function Show-TrayMenu {
    if (-not $script:trayMenu) { $script:trayMenu = New-TrayMenu }
    $m = $script:trayMenu
    $name = Format-KitVersion (Get-StudioKitTag)
    $script:trayParts.Head.Text = if ($name) { "KOAXIA TTS  $([char]0x00B7)  $($name.ToUpper())" } else { 'KOAXIA TTS' }
    $script:trayParts.Line.Text = (Find-El 'StateLineText').Text
    $script:trayParts.Dot.Fill = (Find-El 'StateDot').Fill
    $script:trayParts.Server.Content.Text = if ($null -ne $script:lastHealth) { 'Restart server' } else { 'Start server' }
    # At the pointer, inside the work area (the taskbar can be on any edge). The pointer is in pixels, the window in
    # device-independent units.
    $scale = 1.0
    try { $g = [Drawing.Graphics]::FromHwnd([IntPtr]::Zero); $scale = $g.DpiX / 96.0; $g.Dispose() } catch { }
    $pos = [Windows.Forms.Cursor]::Position
    $x = $pos.X / $scale
    $y = $pos.Y / $scale
    $m.Content.Measure((New-Object Windows.Size([double]::PositiveInfinity, [double]::PositiveInfinity)))
    $size = $m.Content.DesiredSize
    $work = [Windows.SystemParameters]::WorkArea
    $left = [Math]::Max($work.Left, [Math]::Min($x - $size.Width + 10, $work.Right - $size.Width))
    $top = if ($y - $size.Height -ge $work.Top) { $y - $size.Height + 10 } else { $y - 10 }
    $top = [Math]::Max($work.Top, [Math]::Min($top, $work.Bottom - $size.Height))
    $m.Left = $left
    $m.Top = $top
    $m.Show()
    # The menu takes the focus, so a click anywhere else closes it (Deactivated) like a native menu
    [void]$m.Activate()
}

function New-AppTrayIcon {
    try {
        Add-Type -AssemblyName System.Windows.Forms, System.Drawing
        $icon = New-Object Windows.Forms.NotifyIcon
        $img = Get-TrayImage 'grey'
        if ($img) { $icon.Icon = $img }
        $icon.Text = 'Koaxia TTS'
        $icon.Add_MouseClick({
            param($sender, $e)
            # An error here would end the app's message loop: it goes to app.log instead
            try {
                if ($e.Button -eq [Windows.Forms.MouseButtons]::Right) { Show-TrayMenu }
                elseif ($e.Button -eq [Windows.Forms.MouseButtons]::Left) { Show-AppWindow }
            } catch { Write-AppLog "tray click: $($_.Exception.Message)" }
        })
        $icon.Add_BalloonTipClicked({ Show-AppWindow })
        $icon.Visible = $true
        return $icon
    } catch {
        Write-AppLog "no tray icon: $($_.Exception.Message)"
        return $null
    }
}

if (-not $env:KAFKA_UI_SHOT) {
    $script:trayIcon = New-AppTrayIcon
    # A second start (the Start menu, a shortcut) asks this one to show its window; the installer asks it to close
    try {
        $script:showEvent = New-Object Threading.EventWaitHandle($false, [Threading.EventResetMode]::AutoReset, $AppShowEventName)
        $script:exitEvent = New-Object Threading.EventWaitHandle($false, [Threading.EventResetMode]::AutoReset, $AppExitEventName)
        $appEventTimer = New-Object Windows.Threading.DispatcherTimer
        $appEventTimer.Interval = [TimeSpan]::FromMilliseconds(400)
        $appEventTimer.Add_Tick({
            try {
                if ($script:exitEvent.WaitOne(0)) { Exit-AppForUpdate; return }
                if ($script:showEvent.WaitOne(0)) { Show-AppWindow }
            } catch { Write-AppLog "app event: $($_.Exception.Message)" }
        })
        $appEventTimer.Start()
    } catch {
        Write-AppLog "no show event: $($_.Exception.Message)"
    }
}
$pollTimer.Add_Tick({ Update-TrayState })

$window.Add_Closing({
    param($sender, $e)
    # X and Alt+F4 hide to the tray; only Quit (or the installer, or a screenshot run) ends the app
    if ($script:appQuitting -or $env:KAFKA_UI_SHOT -or -not $script:trayIcon) { return }
    $e.Cancel = $true
    try { Hide-AppWindow } catch { Write-AppLog "hiding to the tray: $($_.Exception.Message)" }
})
# APP:END

$window.Add_Closed({
    Stop-ActiveSpeech
    $animTimer.Stop()
    $pollTimer.Stop()
    $updateTimer.Stop()
    Stop-UpdateDownload
    if ($appEventTimer) { $appEventTimer.Stop() }
    if ($studioCallPoll) { $studioCallPoll.Stop() }
    Remove-TrayIcon
    foreach ($ev in @($script:showEvent, $script:exitEvent)) { if ($ev) { try { $ev.Dispose() } catch { } } }
    try { $mutex.ReleaseMutex(); $mutex.Dispose() } catch { }
    # The app's message loop (below) ends with its window
    $window.Dispatcher.InvokeShutdown()
})

Apply-GlassTheme
Select-HelperTab 0
if ($env:KAFKA_UI_TAB) { $shotTab = 0; if ([int]::TryParse($env:KAFKA_UI_TAB, [ref]$shotTab)) { Select-HelperTab $shotTab } }
Update-LiveStatus
if ($script:appOwnsServer) {
    # Opening the app asks for the voice: a Quit before no longer keeps it down, and a server that is not
    # running is started now (Update-TrayState starts it again if it stops while the app is open)
    Clear-AppQuitFlag
    Write-AppLog "Koaxia TTS opened$(if ($StartMinimized) { ' in the tray' }) (pid $PID)"
    if ($null -eq $script:lastHealth) { Start-AppServer 'the app opened' }
}
Update-TrayState
Update-PcHealthChecks
Update-WowAddonDetection
Start-UpdateCheck
[void](Add-ChatBubble 'Kafka' "Type a sentence below and press Enter to hear my voice through Spoken Players, or click Play greeting above." $false)
(Find-El 'SpeakInput').Focus() | Out-Null
# ---- Dev / CI screenshot hook (install/tests/ui_checks.ps1): KAFKA_UI_SHOT=<file.png> renders this window once, then closes ----
if ($env:KAFKA_UI_SHOT) {
    $window.Add_ContentRendered({
        $shotTimer = New-Object Windows.Threading.DispatcherTimer
        $shotTimer.Interval = [TimeSpan]::FromMilliseconds(1600)
        $shotTimer.Add_Tick({
            param($sender, $tickArgs)
            $sender.Stop()
            try {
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

# The window and the tray icon share this message loop. Not ShowDialog: hiding a window shown that way ends its
# loop, and with it the app. At logon (-StartMinimized) the app starts in the tray, its window not shown yet.
if ($StartMinimized -and $script:trayIcon) {
    Suspend-Hero   # nothing moves until the window is first shown (Update-HeroAwake wakes it then)
} else {
    $window.Show()
}
try {
    [Windows.Threading.Dispatcher]::Run()
} finally {
    Remove-TrayIcon
}
