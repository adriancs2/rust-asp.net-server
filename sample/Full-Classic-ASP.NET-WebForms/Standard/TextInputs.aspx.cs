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
    public partial class TextInputsPage : BasePage
    {
        protected void Page_Load(object sender, EventArgs e)
        {
            if (!IsPostBack)
                txtNotes.Text = "First line\nSecond <line>";
        }

        protected void Page_PreRender(object sender, EventArgs e)
        {
            lblToken.Text = hidToken.Value;
        }

        protected void Any_TextChanged(object sender, EventArgs e)
        {
            TextBox box = (TextBox)sender;
            Log("TextChanged: {0} = {1}", box.ID, box.Text.Replace("\r\n", " | "));
        }

        protected void hidToken_ValueChanged(object sender, EventArgs e)
        {
            Log("ValueChanged: {0}", hidToken.Value);
        }

        protected void btnSubmit_Click(object sender, EventArgs e)
        {
            StringBuilder text = new StringBuilder();
            text.Append(txtName.Text.Trim()).Append("; ");
            text.AppendFormat("password length {0}; ", txtPassword.Text.Length);
            text.Append(txtEmail.Text).Append("; ").Append(txtAge.Text).Append("; ").Append(txtStart.Text);
            litResult.Text = text.ToString();
        }
    }
}
