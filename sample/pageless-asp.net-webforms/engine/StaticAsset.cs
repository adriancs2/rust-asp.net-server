using System.Web.Hosting;
using System.IO;

public static class StaticAsset
{
    static string Version(string assetPath) => File.GetLastWriteTimeUtc(HostingEnvironment.MapPath("~" + assetPath)).Ticks.ToString();

    public static string Css(string assetPath) => $"<link rel='stylesheet' href='{assetPath}?v={Version(assetPath)}'>";

    public static string Script(string assetPath) => $"<script defer src='{assetPath}?v={Version(assetPath)}'></script>";
}
