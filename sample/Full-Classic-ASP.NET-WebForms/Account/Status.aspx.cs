using System;
using System.Collections;
using System.Collections.Generic;
using System.Data;
using System.Drawing;
using System.Linq;
using System.Text;
using System.Web;
using System.Web.UI;
using System.Web.UI.HtmlControls;
using System.Web.UI.WebControls;

namespace ClassASPNET
{
    public partial class StatusPage : BasePage
    {
        protected void Page_Load(object sender, EventArgs e)
        {
            lblIdentity.Text = string.Format("Authenticated {0}; name '{1}'; type '{2}'; administrator {3}; roles {4}; last login {5}",
                Request.IsAuthenticated, User.Identity.Name, User.Identity.AuthenticationType, User.IsInRole("Administrators"),
                string.Join("+", System.Web.Security.Roles.GetRolesForUser(User.Identity.Name)), Session["LastLogin"] ?? "none");
        }

        protected void lvStatus_ViewChanged(object sender, EventArgs e)
        {
            Log("ViewChanged");
        }

        protected void lsStatus_LoggingOut(object sender, LoginCancelEventArgs e)
        {
            Session["LastLogin"] = null;
        }

        protected void lsStatus_LoggedOut(object sender, EventArgs e)
        {
            Session["SignedOut"] = true;
        }
    }
}
