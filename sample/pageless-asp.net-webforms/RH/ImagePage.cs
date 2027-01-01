using System.Web;
using System.IO;

namespace RH
{
    public class ImagePage
    {
        public static void HandleRequest(string key)
        {
            if (!Repo.IsValidImageKey(key))
            {
                ApiHelper.Missing();
                return;
            }

            string path = Path.Combine(Repo.Uploads, key);

            if (!File.Exists(path))
            {
                ApiHelper.Missing();
                return;
            }

            var context = HttpContext.Current;
            context.Response.ContentType = key.EndsWith(".png") ? "image/png" : "image/jpeg";
            context.Response.AppendHeader("X-Content-Type-Options", "nosniff");
            context.Response.WriteFile(path);
        }
    }
}
