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
    public partial class LifecyclePage : BasePage
    {
        public string Message { get { return txtValue.Text; } }

        protected override void OnPreInit(EventArgs e) { base.OnPreInit(e); Log("OnPreInit"); }
        protected void Page_Init(object sender, EventArgs e) { Log("Page_Init"); }
        protected void Page_InitComplete(object sender, EventArgs e) { Log("Page_InitComplete"); }
        protected override void OnPreLoad(EventArgs e) { base.OnPreLoad(e); Log("OnPreLoad"); }
        protected void Page_Load(object sender, EventArgs e) { Log("Page_Load"); }
        protected void Page_LoadComplete(object sender, EventArgs e) { Log("Page_LoadComplete"); }
        protected void Page_PreRender(object sender, EventArgs e) { Log("Page_PreRender"); }
        protected override void LoadViewState(object savedState) { base.LoadViewState(savedState); Log("LoadViewState"); }
        protected override void RaisePostBackEvent(IPostBackEventHandler sourceControl, string eventArgument)
        {
            Log("RaisePostBackEvent");
            base.RaisePostBackEvent(sourceControl, eventArgument);
        }

        protected void txtValue_Init(object sender, EventArgs e) { Log("TextBox Init"); }
        protected void txtValue_Load(object sender, EventArgs e) { Log("TextBox Load"); }
        protected void txtValue_PreRender(object sender, EventArgs e) { Log("TextBox PreRender"); }
        protected void txtValue_TextChanged(object sender, EventArgs e) { Log("TextBox TextChanged: {0}", txtValue.Text); }
        protected void btnGo_Click(object sender, EventArgs e) { Log("Button Click"); }

        protected void btnTransfer_Click(object sender, EventArgs e)
        {
            Server.Transfer("~/Framework/Target.aspx");
        }

        protected void btnRedirect_Click(object sender, EventArgs e)
        {
            Response.Redirect("~/Framework/Target.aspx?from=redirect");
        }

        protected void btnFail_Click(object sender, EventArgs e)
        {
            try
            {
                throw new InvalidOperationException("Raised on purpose");
            }
            catch (InvalidOperationException ex)
            {
                Log("Caught {0}: {1}", ex.GetType().Name, ex.Message);
            }
            finally
            {
                Log("Finally block");
            }
        }
    }
}
