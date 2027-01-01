using System;
using System.Web;
using System.Text.RegularExpressions;
using System.IO;

public class CmsApplication : HttpApplication
{
    protected void Application_Start(object sender, EventArgs eventArgs)
    {
        Repo.Initialize();
    }

    protected void Application_BeginRequest(object sender, EventArgs eventArgs)
    {
        try
        {
            string requestPath = Request.Path.ToLowerInvariant().TrimEnd('/');

            if (requestPath.EndsWith(".axd") || Regex.IsMatch(requestPath, @"^/(app_data|bin|obj|seed)(/|$)"))
            {
                ApiHelper.Missing();
                return;
            }

            if (requestPath.StartsWith("/.well-known/"))
            {
                if (Regex.IsMatch(Request.Path, @"^/\.well-known/acme-challenge/[\w-]+$") && File.Exists(Request.PhysicalPath))
                {
                    Response.ContentType = "text/plain";
                    Response.WriteFile(Request.PhysicalPath);
                }
                else
                {
                    ApiHelper.Missing();
                }

                return;
            }

            if (requestPath.StartsWith("/assets/"))
            {
                if (HttpRuntime.UsingIntegratedPipeline)
                {
                    Context.Items["StaticFile"] = true;
                    return;
                }

                // Hearth uses classic hosting, which lacks the IIS SVG MIME mapping and mutable headers.
                if (!Regex.IsMatch(requestPath, @"^/assets/(?:[a-z0-9_-]+/)*[a-z0-9_-]+\.(css|js|svg)$") || !File.Exists(Request.PhysicalPath))
                {
                    ApiHelper.Missing();
                    return;
                }

                Response.ContentType = requestPath.EndsWith(".svg") ? "image/svg+xml" : requestPath.EndsWith(".css") ? "text/css" : "application/javascript";
                Context.Items["assetCache"] = requestPath.EndsWith(".svg") || Request.QueryString["v"] != null ? "public, max-age=31536000, immutable" : "public, no-cache";
                string tag = "\"" + File.GetLastWriteTimeUtc(Request.PhysicalPath).Ticks + "\"";
                Response.AppendHeader("ETag", tag);

                if (Request.Headers["If-None-Match"] == tag)
                {
                    Response.StatusCode = 304;
                }
                else
                {
                    Response.WriteFile(Request.PhysicalPath);
                }

                return;
            }

            Repo.Initialize();
            AppSession.TryRestoreFromCookie();

            switch (requestPath)
            {
                case "":
                case "/home":
                    RH.HomePage.HandleRequest("");
                    break;

                case "/admin":
                case "/login":
                    RH.AdminPage.HandleRequest("");
                    break;

                case "/admin/user":
                    RH.AdminPage.HandleUsers();
                    break;

                case "/media":
                    RH.MediaPage.HandleRequest();
                    break;

                case "/mediaapi":
                    RH.MediaApi.HandleRequest();
                    break;

                case "/adminapi":
                    RH.AdminApi.HandleRequest();
                    break;

                case "/journalapi":
                    RH.HomeApi.HandleRequest();
                    break;

                default:
                    if (requestPath.StartsWith("/image/"))
                    {
                        RH.ImagePage.HandleRequest(requestPath.Substring(7));
                    }
                    else if (requestPath.StartsWith("/story/"))
                    {
                        RH.HomePage.HandleRequest(requestPath.Substring(7));
                    }
                    else if (requestPath.StartsWith("/edit/"))
                    {
                        RH.AdminPage.HandleRequest(requestPath.Substring(6));
                    }
                    else
                    {
                        ApiHelper.Missing();
                    }

                    break;
            }
        }
        catch (Exception exception)
        {
            Response.Clear();
            Response.StatusCode = 500;
            Response.Write("Unable to process this request.");

            try
            {
                File.AppendAllText(Server.MapPath("~/App_Data/errors.log"), DateTime.UtcNow + " " + exception + Environment.NewLine);
            }
            catch
            {
            }
        }
        finally
        {
            if (Context.Items["StaticFile"] == null)
            {
                ApiHelper.EndResponse();
            }
        }
    }

    protected void Application_PreSendRequestHeaders(object sender, EventArgs eventArgs)
    {
        try
        {
            var headers = Response.Headers;

            foreach (string key in new[]
            {
                "Server",
                "X-Powered-By",
                "X-AspNet-Version",
                "Expires",
                "Pragma"
            }

            )
            {
                headers.Remove(key);
            }

            if (Context.Items["StaticFile"] != null)
            {
                headers["Cache-Control"] = Response.StatusCode >= 400
                    ? "no-store"
                    : (!String.IsNullOrEmpty(Request.QueryString["v"]) || Regex.IsMatch(Request.Path, @"(?i)\.(svg|png|gif|jpe?g|webp|ico)$"))
                    ? "public, max-age=31536000, immutable"
                    : "public, no-cache";
            }
        }
        catch (HttpException)
        {
        }
        catch (PlatformNotSupportedException)
        {
        }
    }
}
