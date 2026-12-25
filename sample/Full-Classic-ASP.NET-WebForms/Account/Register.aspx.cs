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
    public partial class RegisterPage : BasePage
    {
        protected void Page_PreRender(object sender, EventArgs e)
        {
            List<string> names = new List<string>();
            foreach (System.Web.Security.MembershipUser user in System.Web.Security.Membership.GetAllUsers())
                names.Add(user.UserName);
            lblAccounts.Text = string.Join(", ", names);
        }

        protected void ctlRegister_CreatingUser(object sender, LoginCancelEventArgs e)
        {
            Log("CreatingUser: {0}", ctlRegister.UserName);
        }

        protected void ctlRegister_CreatedUser(object sender, EventArgs e)
        {
            Log("CreatedUser: {0}, {1}", ctlRegister.UserName, ctlRegister.Email);
        }

        protected void ctlRegister_CreateUserError(object sender, CreateUserErrorEventArgs e)
        {
            Log("CreateUserError: {0}", e.CreateUserError);
        }
    }
}
