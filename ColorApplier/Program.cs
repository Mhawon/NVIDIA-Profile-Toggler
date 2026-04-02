using System;
using System.Collections.Generic;
using System.Linq;
using System.Threading;
using System.Windows.Forms;
using NvAPIWrapper.Display;

namespace ColorApplier
{
    public class ProfileSettings
    {
        public int vibrance { get; set; } = 50;
        public float brightness { get; set; } = 0.5f;
        public float contrast { get; set; } = 0.5f;
        public float gamma { get; set; } = 1.0f;
    }

    public static class Program
    {
        private const int SystemDefaultVibrance = 50;

        private sealed class DisplayTarget
        {
            public Display NvDisplay { get; }
            public WindowsDisplayAPI.Display WinDisplay { get; }

            public DisplayTarget(Display nvDisplay, WindowsDisplayAPI.Display winDisplay)
            {
                NvDisplay = nvDisplay;
                WinDisplay = winDisplay;
            }
        }

        [STAThread]
        public static int Main(string[] args)
        {
            System.Threading.Thread.CurrentThread.CurrentCulture = System.Globalization.CultureInfo.InvariantCulture;
            System.Threading.Thread.CurrentThread.CurrentUICulture = System.Globalization.CultureInfo.InvariantCulture;

            Application.SetHighDpiMode(HighDpiMode.SystemAware);
            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);
            
            var settings = new ProfileSettings();
            var targetDisplayNames = new List<string>();

            // --- Argument Parsing ---
            Console.WriteLine("LOG: Parsing arguments...");
            for (int i = 0; i < args.Length; i++)
            {
                switch (args[i].ToLower())
                {
                    case "--vibrance":
                        if (i + 1 < args.Length && int.TryParse(args[++i], out int vibrance))
                        {
                            settings.vibrance = vibrance;
                        }
                        break;
                    case "--brightness":
                        if (i + 1 < args.Length && float.TryParse(args[++i], System.Globalization.NumberStyles.Any, System.Globalization.CultureInfo.InvariantCulture, out float brightness))
                        {
                            settings.brightness = brightness;
                        }
                        break;
                    case "--contrast":
                        if (i + 1 < args.Length && float.TryParse(args[++i], System.Globalization.NumberStyles.Any, System.Globalization.CultureInfo.InvariantCulture, out float contrast))
                        {
                            settings.contrast = contrast;
                        }
                        break;
                    case "--gamma":
                        if (i + 1 < args.Length && float.TryParse(args[++i], System.Globalization.NumberStyles.Any, System.Globalization.CultureInfo.InvariantCulture, out float gamma))
                        {
                            settings.gamma = gamma;
                        }
                        break;
                    case "--display":
                        if (i + 1 < args.Length) targetDisplayNames.Add(args[++i]);
                        break;
                }
            }
            Console.WriteLine($"LOG: Parsed settings: Vibrance={settings.vibrance}, Brightness={settings.brightness}, Contrast={settings.contrast}, Gamma={settings.gamma}");
            Console.WriteLine($"LOG: Parsed displays: {string.Join(", ", targetDisplayNames)}");

            // --- Main Logic ---
            try
            {
                Console.WriteLine("LOG: Initializing NvAPIWrapper...");
                NvAPIWrapper.NVIDIA.Initialize();
                
                var allNvDisplays = Display.GetDisplays().ToList();
                var allWinDisplays = WindowsDisplayAPI.Display.GetDisplays().ToList();
                Console.WriteLine($"LOG: Found {allNvDisplays.Count} total NVIDIA displays and {allWinDisplays.Count} total Windows displays.");

                var targetDisplays = ResolveDisplayTargets(allNvDisplays, allWinDisplays, targetDisplayNames);

                if (!targetDisplays.Any())
                {
                    Console.WriteLine("ERROR: No targeted displays were found to apply settings to.");
                    return 1;
                }

                ApplySettings(true, targetDisplays, null);
                Console.WriteLine("LOG: Applying reset settings. Waiting 150ms...");
                Thread.Sleep(150);

                Console.WriteLine("LOG: Applying profile settings...");
                ApplySettings(false, targetDisplays, settings);
                Console.WriteLine("LOG: Profile settings applied.");
            }
            catch (Exception ex)
            {
                Console.WriteLine($"FATAL: An exception occurred in Main: {ex}");
                return 1;
            }
            finally
            {
                Console.WriteLine("LOG: Unloading NvAPIWrapper.");
                NvAPIWrapper.NVIDIA.Unload();
            }

            Console.WriteLine("LOG: ColorApplier finished successfully.");
            return 0;
        }

        private static List<DisplayTarget> ResolveDisplayTargets(
            List<Display> allNvDisplays,
            List<WindowsDisplayAPI.Display> allWinDisplays,
            List<string> targetDisplayNames)
        {
            var winDisplaysByName = allWinDisplays
                .GroupBy(d => d.DeviceName, StringComparer.OrdinalIgnoreCase)
                .ToDictionary(g => g.Key, g => g.First(), StringComparer.OrdinalIgnoreCase);

            var requestedNames = targetDisplayNames.Any()
                ? targetDisplayNames
                : allNvDisplays.Select(d => d.Name).ToList();

            if (!targetDisplayNames.Any())
            {
                Console.WriteLine("LOG: No specific displays targeted, applying to all matched displays.");
            }

            var targets = new List<DisplayTarget>();

            foreach (var requestedName in requestedNames.Distinct(StringComparer.OrdinalIgnoreCase))
            {
                var nvDisplay = allNvDisplays.FirstOrDefault(d => string.Equals(d.Name, requestedName, StringComparison.OrdinalIgnoreCase));
                if (nvDisplay == null)
                {
                    Console.WriteLine($"WARN: NVIDIA display '{requestedName}' was not found.");
                    continue;
                }

                WindowsDisplayAPI.Display? winDisplay = null;

                if (!winDisplaysByName.TryGetValue(requestedName, out winDisplay))
                {
                    int nvIndex = allNvDisplays.IndexOf(nvDisplay);
                    if (nvIndex >= 0 && nvIndex < allWinDisplays.Count)
                    {
                        winDisplay = allWinDisplays[nvIndex];
                        Console.WriteLine($"WARN: Windows display '{requestedName}' was not found by name. Falling back to index {nvIndex} -> '{winDisplay.DeviceName}'.");
                    }
                    else
                    {
                        Console.WriteLine($"WARN: Windows display '{requestedName}' was not found.");
                        continue;
                    }
                }

                targets.Add(new DisplayTarget(nvDisplay, winDisplay));
            }

            Console.WriteLine($"LOG: Resolved {targets.Count} display target(s).");
            return targets;
        }

        private static void ApplySettings(bool isReset, List<DisplayTarget> targetDisplays, ProfileSettings? settings)
        {
            Console.WriteLine($"LOG: ApplySettings called. isReset = {isReset}");
            try
            {
                foreach (var targetDisplay in targetDisplays)
                {
                    var nvDisplay = targetDisplay.NvDisplay;
                    var winDisplay = targetDisplay.WinDisplay;

                    Console.WriteLine($"LOG: Processing target display '{nvDisplay.Name}'.");
                    Console.WriteLine($"LOG: Matched NV display '{nvDisplay.Name}' to Win display '{winDisplay.DeviceName}'.");

                    try
                    {
                        if (isReset)
                        {
                            Console.WriteLine($"LOG: Resetting settings for '{winDisplay.DeviceName}'.");
                            nvDisplay.DigitalVibranceControl.CurrentLevel = SystemDefaultVibrance;
                            winDisplay.GammaRamp = new WindowsDisplayAPI.DisplayGammaRamp();
                        }
                        else
                        {
                            if (settings != null)
                            {
                                Console.WriteLine($"LOG: Applying full profile to '{winDisplay.DeviceName}'.");
                                nvDisplay.DigitalVibranceControl.CurrentLevel = settings.vibrance;
                                winDisplay.GammaRamp = new WindowsDisplayAPI.DisplayGammaRamp(settings.brightness, settings.contrast, settings.gamma);
                                Console.WriteLine($"LOG: Applied Vibrance={settings.vibrance}, Brightness={settings.brightness}, Contrast={settings.contrast}, Gamma={settings.gamma}");
                            }
                        }
                    }
                    catch (Exception ex)
                    {
                        Console.WriteLine($"ERROR: Failed to apply settings to display '{winDisplay.DeviceName}': {ex}");
                    }
                }
            }
            catch (Exception ex)
            {
                Console.WriteLine($"ERROR: An exception occurred in ApplySettings: {ex}");
            }
        }
    }
}
