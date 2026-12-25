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
    public partial class PasswordPage : BasePage
    {
        protected void ctlChange_ChangingPassword(object sender, LoginCancelEventArgs e)
        {
            Log("ChangingPassword");
        }

        protected void ctlChange_ChangedPassword(object sender, EventArgs e)
        {
            Log("ChangedPassword");
        }

        protected void ctlChange_ChangePasswordError(object sender, EventArgs e)
        {
            Log("ChangePasswordError");
        }
    }
}
