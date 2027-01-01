using System;
using System.Web;
using System.Collections.Concurrent;
using System.Security.Cryptography;
using System.Text;
using System.IO;

public static class AppSession
{
    static HttpContext CurrentContext => HttpContext.Current;

    static readonly ConcurrentDictionary<string, long> Memory = new ConcurrentDictionary<string, long>();
    static readonly long Window = TimeSpan.FromDays(7).Ticks;
    public static bool IsLoggedIn => CurrentContext.Items["editor"] != null;

    public static bool Local => CurrentContext.Request.IsLocal && CurrentContext.Request.Url.Host.Equals("localhost", StringComparison.OrdinalIgnoreCase);

    public static bool IsDevelopmentEnabled => Local;

    public static string Hash(string text)
    {
        using (var hashAlgorithm = SHA256.Create())
        {
            return BitConverter.ToString(hashAlgorithm.ComputeHash(Encoding.UTF8.GetBytes(text))).Replace("-", "");
        }
    }

    static string Token()
    {
        var bytes = new byte[32];
        using (var generator = RandomNumberGenerator.Create())
        {
            generator.GetBytes(bytes);
        }

        return BitConverter.ToString(bytes).Replace("-", "");
    }

    static string Read(string name) => CurrentContext.Request.Cookies[name]?.Value ?? "";

    static void Cookie(string name, string value, long expiry)
    {
        CurrentContext.Response.Cookies.Set(new HttpCookie(name, value)
        {
            HttpOnly = true,
            Secure = CurrentContext.Request.IsSecureConnection,
            SameSite = SameSiteMode.Lax,
            Expires = new DateTime(expiry, DateTimeKind.Utc)
        });
    }

    static void Issue(string login, long expiry)
    {
        string key = Token();
        Memory[key] = expiry;
        Cookie("ssid", key, expiry);
        Cookie("lsid", login, expiry);
        CurrentContext.Items["editor"] = true;
    }

    public static void TryRestoreFromCookie()
    {
        string sessionId = Read("ssid"), login = Read("lsid");

        if (login.Length != 64)
        {
            return;
        }

        long now = DateTime.UtcNow.Ticks;
        bool cached = Memory.TryGetValue(sessionId, out long expiry);

        if (!cached)
        {
            expiry = Repo.Session(Hash(login));
        }

        if (expiry <= now)
        {
            Memory.TryRemove(sessionId, out _);
            return;
        }

        if (expiry - now < Window / 12)
        {
            expiry = Repo.Session(Hash(login), now + Window);
            Memory.TryRemove(sessionId, out _);
            cached = false;
        }

        if (!cached)
        {
            Issue(login, expiry);
        }

        CurrentContext.Items["editor"] = true;
    }

    public static void Login(string username = null)
    {
        Logout();
        string login = Token();
        Issue(login, Repo.Session(Hash(login), DateTime.UtcNow.Ticks + Window));
        if (!string.IsNullOrEmpty(username))
        {
            CurrentContext.Items["editor_user"] = username;
        }
    }

    public static void Logout()
    {
        Memory.TryRemove(Read("ssid"), out _);

        if (Read("lsid").Length == 64)
        {
            Repo.Session(Hash(Read("lsid")), -1);
        }

        Cookie("ssid", "", DateTime.UtcNow.AddDays(-1).Ticks);
        Cookie("lsid", "", DateTime.UtcNow.AddDays(-1).Ticks);
    }
}
