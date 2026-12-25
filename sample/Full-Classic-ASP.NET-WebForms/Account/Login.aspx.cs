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
    public partial class LoginPage : BasePage
    {
        protected void ctlLogin_LoggingIn(object sender, LoginCancelEventArgs e)
        {
            Log("LoggingIn: {0}", ctlLogin.UserName);
        }

        protected void ctlLogin_LoggedIn(object sender, EventArgs e)
        {
            Session["LastLogin"] = ctlLogin.UserName;
        }

        protected void ctlLogin_LoginError(object sender, EventArgs e)
        {
            Log("LoginError: {0}", ctlLogin.UserName);
        }

        protected void ctlRecovery_VerifyingUser(object sender, LoginCancelEventArgs e)
        {
            Log("VerifyingUser: {0}", ctlRecovery.UserName);
        }

        protected void ctlRecovery_SendingMail(object sender, MailMessageEventArgs e)
        {
            Log("Mail for {0} was not sent", e.Message.To[0].Address);
            e.Cancel = true;
        }
    }
}
