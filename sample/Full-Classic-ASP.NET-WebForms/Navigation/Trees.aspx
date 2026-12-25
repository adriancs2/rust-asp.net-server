<%@ Page Title="TreeView" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="Trees.aspx.cs" Inherits="ClassASPNET.TreesPage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<div class="cols">
    <div class="card">
        <h2><i class="fa-solid fa-folder-tree"></i> Static nodes</h2>
        <asp:TreeView ID="tvFiles" runat="server" ShowCheckBoxes="Leaf" ShowLines="false" ExpandDepth="1" OnSelectedNodeChanged="tvFiles_SelectedNodeChanged" OnTreeNodeCheckChanged="tvFiles_TreeNodeCheckChanged" OnTreeNodeExpanded="tvFiles_TreeNodeExpanded" OnTreeNodeCollapsed="tvFiles_TreeNodeCollapsed" EnableClientScript="false">
            <Nodes>
                <asp:TreeNode Text="Project" Value="project">
                    <asp:TreeNode Text="Source" Value="src"><asp:TreeNode Text="main.rs" Value="main" Checked="true" /><asp:TreeNode Text="vm.rs" Value="vm" /></asp:TreeNode>
                    <asp:TreeNode Text="Readme" Value="readme" />
                </asp:TreeNode>
                <asp:TreeNode Text="Dashboard" NavigateUrl="~/Default.aspx" />
            </Nodes>
            <SelectedNodeStyle Font-Bold="true" />
        </asp:TreeView>
        <asp:Button ID="btnExpand" runat="server" Text="Expand all" OnClick="btnExpand_Click" />
        <asp:Button ID="btnCollapse" runat="server" Text="Collapse all" OnClick="btnCollapse_Click" CssClass="btn-plain" />
        <asp:Button ID="btnChecked" runat="server" Text="Show checked" OnClick="btnChecked_Click" CssClass="btn-plain" />
        <asp:Label ID="lblTree" runat="server" CssClass="result" Text="No node selected." />
    </div>
    <div class="card">
        <h2><i class="fa-solid fa-file-code"></i> Bound to XML</h2>
        <asp:XmlDataSource ID="xdsCatalog" runat="server" DataFile="~/App_Data/catalog.xml" />
        <asp:TreeView ID="tvXml" runat="server" DataSourceID="xdsCatalog" ImageSet="Arrows">
            <DataBindings><asp:TreeNodeBinding DataMember="catalog" Text="Catalogue" SelectAction="None" /><asp:TreeNodeBinding DataMember="section" TextField="name" ValueField="code" /><asp:TreeNodeBinding DataMember="item" TextField="name" /></DataBindings>
        </asp:TreeView>
    </div>
    <div class="card">
        <h2><i class="fa-solid fa-sitemap"></i> Bound to the site map</h2>
        <asp:SiteMapDataSource ID="smdsTree" runat="server" />
        <asp:TreeView ID="tvSite" runat="server" DataSourceID="smdsTree" ShowExpandCollapse="false" NodeIndent="12" />
    </div>
</div>
</asp:Content>
