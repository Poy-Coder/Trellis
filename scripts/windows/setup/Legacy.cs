using System;
using System.Collections.Generic;
using System.IO;

namespace TrellisSetup
{
    // SHA-256 from the Windows ZIPs of the original portable-only releases.
    // Use the pair only when someone removed START-HERE.txt. Never start a
    // program to ask what version it is.
    internal static class Legacy
    {
        private static readonly Dictionary<string, string[]> Pairs = new Dictionary<string, string[]> {
            { "9dc1ac88607d53f51ac0512b9797b98d366100fd05c8cc35686355d593dc9444",
              new[] { "0.6.0", "ce004298dbd9052353f442ef04ea3415c9d38825d0e7be38597b73fc10c5c094" } },
            { "2346e825603d9e3bea0e1ffd94994636e52649e7a4e274e0d0575c5211dd1bd1",
              new[] { "0.7.0", "fb4879631f3473cbe3840b88678f545fea2a16068c72ccd50e8f69a36b99aec3" } },
            { "db1bb5fd95b0234622219887a2b8cbe43a4228de017fa09931e61c081ac27a75",
              new[] { "0.8.0", "17cd77fbc1f9ce86e35e708237edc60adcfc91a337bb37b2b9835b8cbd09363a" } },
            { "bb5fe5869981e75985f512204e9fd20768bd58708a55c2d408b0daefd309d9c7",
              new[] { "0.9.0", "b0a61fc6000eaf9b65f15ae091569f70e2288cb753dca70956e93b1c0c979048" } },
            { "3a90532cbbc0da8201a4411c97fc1c41af12b8c542cb91b03844266b596c8f68",
              new[] { "0.10.0", "f657f6d520cd95b445ec58143c1e7d07479dc29f763d9734adfd35e37722623a" } },
            { "a289e684fc9c94365dbb74401c8bb988333fec0193bd2142b79b575528f1fccc",
              new[] { "0.11.0", "2a38e3d4c8239d2828841022d97920b86cd026bfae2e223b96b1a5cfc81ab4e8" } },
            { "8088883f4622f8957f6bc07223dc056d9a91569394814bd8d79102c6b6081573",
              new[] { "0.12.0", "c70f3f2f1cd37e4284bb15104ee7dc3b399282ab542296b1444da897d43a19b6" } },
        };

        internal static Version Identify(string desktop, string hub)
        {
            if (!File.Exists(desktop) || !File.Exists(hub)) return null;
            Location.CheckEntry(desktop, false);
            Location.CheckEntry(hub, false);
            string[] pair;
            if (!Pairs.TryGetValue(Payload.HashFile(desktop), out pair) || Payload.HashFile(hub) != pair[1])
                return null;
            return new Version(pair[0]);
        }

        internal const string Ui = "hub-ui.exe";
        internal static bool IsRetired(string hash)
        {
            return hash == "fa757a278cc49930e3b55f22c541923e81640df240de8d6ed66a1f0cf24d0615" ||
                   hash == "e12621dcc6d98c7ccc981e436ac94cb31fcc458f8e5dd5c6265a116c0c92683d";
        }

        internal static string RetiredHash(string root)
        {
            var path = Path.Combine(root, Ui);
            try
            {
                if (!File.Exists(path)) return null;
                Location.CheckEntry(path, false);
                long size = new FileInfo(path).Length;
                if (size != 8396288 && size != 6247424) return null;
                string hash = Payload.HashFile(path);
                return IsRetired(hash) ? hash : null;
            }
            catch (Exception) { return null; } // Leave every unknown file alone.
        }
    }
}
