using System.Web;
using System.Web.SessionState;

namespace ClassASPNET
{
    /// <summary>Restores all sample data. The coverage runner calls it before each scenario.</summary>
    public class ResetHandler : IHttpHandler, IRequiresSessionState
    {
        public bool IsReusable { get { return true; } }

        public void ProcessRequest(HttpContext context)
        {
            SampleData.Reset();
            SampleUsers.Reset();
            SampleDatabase.Reset();
            context.Application["Hits"] = 0;
            context.Cache.Remove("Report");
            context.Session.Clear();
            context.Response.ContentType = "text/plain";
            context.Response.Write("reset");
        }
    }
}