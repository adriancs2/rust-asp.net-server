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
    public partial class TreesPage : BasePage
    {
        protected void tvFiles_SelectedNodeChanged(object sender, EventArgs e)
        {
            lblTree.Text = "Selected " + tvFiles.SelectedNode.ValuePath + ", children " + tvFiles.SelectedNode.ChildNodes.Count;
        }

        protected void tvFiles_TreeNodeCheckChanged(object sender, TreeNodeEventArgs e)
        {
            Log("CheckChanged: {0} = {1}", e.Node.Text, e.Node.Checked);
        }

        protected void tvFiles_TreeNodeExpanded(object sender, TreeNodeEventArgs e)
        {
            if (IsPostBack)
                Log("Expanded: {0}", e.Node.Text);
        }

        protected void tvFiles_TreeNodeCollapsed(object sender, TreeNodeEventArgs e)
        {
            Log("Collapsed: {0}", e.Node.Text);
        }

        protected void btnExpand_Click(object sender, EventArgs e)
        {
            tvFiles.ExpandAll();
        }

        protected void btnCollapse_Click(object sender, EventArgs e)
        {
            tvFiles.CollapseAll();
        }

        protected void btnChecked_Click(object sender, EventArgs e)
        {
            lblTree.Text = "Checked:";
            foreach (TreeNode node in tvFiles.CheckedNodes)
                lblTree.Text += " " + node.Text;
            TreeNode found = tvFiles.FindNode("project/src");
            found.ChildNodes.Add(new TreeNode("added.rs", "added"));
        }
    }
}
