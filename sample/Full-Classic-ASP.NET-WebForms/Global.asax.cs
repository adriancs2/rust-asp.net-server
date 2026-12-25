using System;
using System.IO;
using System.Web;

namespace ClassASPNET
{
    public class Global : HttpApplication
    {
        protected void Application_Start(object sender, EventArgs e)
        {
            Directory.CreateDirectory(Server.MapPath("~/App_Data"));
            SampleDatabase.Reset();
            Application["Started"] = "yes";
            Application["Hits"] = 0;
        }

        protected void Session_Start(object sender, EventArgs e)
        {
            Session["Greeting"] = "Welcome";
        }

        protected void Application_BeginRequest(object sender, EventArgs e)
        {
            Context.Items["Trace"] = "BeginRequest";
        }

        protected void Application_Error(object sender, EventArgs e)
        {
            Exception error = Server.GetLastError();
            if (error != null)
                Application["LastError"] = error.GetBaseException().Message;
        }
    }
}