using System;
using System.Collections.Generic;
using System.Web;
using System.Web.UI;
using System.Web.UI.WebControls;

namespace ClassASPNET
{
    public partial class SiteMaster : MasterPage
    {
        protected void Page_Load(object sender, EventArgs e)
        {
            SiteMapNode current = SiteMap.CurrentNode;
            litHeading.Text = current != null ? current.Title : Page.Title;
            lblDescription.Text = current != null ? current.Description : string.Empty;

            rptSections.DataSource = SiteMap.RootNode.ChildNodes;
            rptSections.DataBind();
        }

        protected void rptSections_ItemDataBound(object sender, RepeaterItemEventArgs e)
        {
            if (e.Item.ItemType != ListItemType.Item && e.Item.ItemType != ListItemType.AlternatingItem)
                return;
            SiteMapNode section = (SiteMapNode)e.Item.DataItem;
            Repeater inner = (Repeater)e.Item.FindControl("rptPages");
            inner.DataSource = section.ChildNodes;
            inner.DataBind();
        }

        protected string NavClass(object dataItem)
        {
            SiteMapNode node = (SiteMapNode)dataItem;
            SiteMapNode current = SiteMap.CurrentNode;
            return current != null && current.Url == node.Url ? "active" : "";
        }

        /// <summary>Shows the ordered list of server events raised during this request.</summary>
        public void ShowLog(IList<string> entries)
        {
            pnlLog.Visible = entries.Count > 0;
            blLog.Items.Clear();
            foreach (string entry in entries)
                blLog.Items.Add(new ListItem(entry));
        }
    }
}
