using System.Web;
using Newtonsoft.Json;
using static ApiHelper;

namespace RH
{
    public class MediaApi
    {
        public static void HandleRequest()
        {
            var context = HttpContext.Current;

            if (!Guard.Mutating(false))
            {
                Json(false, "Sign in again.", "", 403);
                return;
            }

            var form = context.Request.Unvalidated.Form;
            string error = null;

            switch (form["action"])
            {
                case "list":
                    break;

                case "upload":
                    var file = context.Request.Files["file"];
                    error = file == null ? "Select an image." : Repo.Upload(file.InputStream, file.ContentLength, file.FileName);
                    break;

                case "rename":
                case "remove":
                    error = Repo.Change(form["key"], (form["label"] ?? "").Trim(), form["action"] == "remove");
                    break;

                default:
                    Json(false, "Unknown action.");
                    return;
            }

            if (error != null)
            {
                Json(false, error);
                return;
            }

            context.Response.ContentType = "application/json";
            context.Response.Write(JsonConvert.SerializeObject(new { success = true, message = "Success", html = MediaPage.Panel(form["picker"] == "1") }));
        }
    }
}
