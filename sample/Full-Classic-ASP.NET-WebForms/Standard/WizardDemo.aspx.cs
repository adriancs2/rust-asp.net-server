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
    public partial class WizardDemoPage : BasePage
    {
        protected void wizOrder_NextButtonClick(object sender, WizardNavigationEventArgs e)
        {
            Log("Next: {0} to {1}", e.CurrentStepIndex, e.NextStepIndex);
            if (e.CurrentStepIndex == 0 && txtCustomer.Text.Trim().Length == 0)
            {
                Log("Cancelled: a customer name is required");
                e.Cancel = true;
            }
        }

        protected void wizOrder_Step(object sender, WizardNavigationEventArgs e)
        {
            Log("Move: {0} to {1}", e.CurrentStepIndex, e.NextStepIndex);
        }

        protected void wizOrder_ActiveStepChanged(object sender, EventArgs e)
        {
            Log("ActiveStepChanged: {0}", wizOrder.ActiveStep.Title);
            if (wizOrder.ActiveStep == stepReview)
            {
                string items = string.Join(", ", cblItems.Items.Cast<ListItem>().Where(i => i.Selected).Select(i => i.Text));
                litReview.Text = txtCustomer.Text + " ordered: " + (items.Length == 0 ? "nothing" : items);
            }
        }

        protected void wizOrder_FinishButtonClick(object sender, WizardNavigationEventArgs e)
        {
            lblDone.Text = "Order placed for " + HttpUtility.HtmlEncode(txtCustomer.Text);
        }

        protected void wizOrder_CancelButtonClick(object sender, EventArgs e)
        {
            Log("Wizard cancelled");
            wizOrder.MoveTo(stepWho);
        }
    }
}
