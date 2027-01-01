using System;
using System.Web;
using Newtonsoft.Json;

public static class ApiHelper
{
    static HttpContext CurrentContext => HttpContext.Current;

    public static string EncodeHtml(string text) => HttpUtility.HtmlEncode(text);

    public static string EncodeAttribute(string text) => HttpUtility.HtmlAttributeEncode(text);

    public static void Missing()
    {
        CurrentContext.Response.StatusCode = 404;
        CurrentContext.Response.Write("<h1>Page not found</h1><a href='/'>Return to Fieldwork</a>");
    }

    public static void Json(bool success, string message, string url = "", int status = 200)
    {
        CurrentContext.Response.StatusCode = status;
        CurrentContext.Response.ContentType = "application/json";
        CurrentContext.Response.Write(JsonConvert.SerializeObject(new { success, message, url }));
    }

    public static void Public(string html)
    {
        string tag = AppSession.Hash(html);
        CurrentContext.Items["public"] = true;
        CurrentContext.Response.AppendHeader("ETag", "\"" + tag + "\"");

        foreach (string headerValue in (CurrentContext.Request.Headers["If-None-Match"] ?? "").Split(','))
        {
            string candidateTag = headerValue.Trim().Replace("W/", "").Trim('"');

            if (candidateTag == tag || candidateTag == "*")
            {
                CurrentContext.Response.StatusCode = 304;
                return;
            }
        }

        CurrentContext.Response.Write(html);
    }

    public static void EndResponse()
    {
        var response = CurrentContext.Response;
        response.TrySkipIisCustomErrors = true;
        response.AppendHeader("Cache-Control", CurrentContext.Items["assetCache"] as string ?? (CurrentContext.Items["public"] != null ? "no-cache" : "no-store"));
        response.AppendHeader("Content-Security-Policy", "default-src 'self'; img-src 'self' https: http: data:; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'");

        try
        {
            response.Flush();
        }
        catch (HttpException)
        {
        }

        response.SuppressContent = true;
        CurrentContext.ApplicationInstance.CompleteRequest();
    }
}
