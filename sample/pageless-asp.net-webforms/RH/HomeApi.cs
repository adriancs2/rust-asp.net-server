using System.Web;

namespace RH
{
    public class HomeApi
    {
        public static void HandleRequest()
        {
            var context = HttpContext.Current;
            string searchQuery = (context.Request.Unvalidated.Form["q"] ?? "").Trim();
            context.Response.Write(HomePage.Cards(searchQuery, searchQuery == "" && Repo.List().Count > 1));
        }
    }
}
