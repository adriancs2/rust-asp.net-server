using System.Web;

public static class Guard
{
    public static bool Mutating(bool login)
    {
        var request = HttpContext.Current.Request;
        return (login || AppSession.IsLoggedIn) &&
            request.HttpMethod == "POST" &&
            request.Headers["Origin"] == request.Url.GetLeftPart(System.UriPartial.Authority) &&
            request.Headers["X-Editor"] == "1";
    }
}
