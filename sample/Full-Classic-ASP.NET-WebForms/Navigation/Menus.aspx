<%@ Page Title="Menu and SiteMapPath" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="Menus.aspx.cs" Inherits="ClassASPNET.MenusPage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<asp:SiteMapDataSource ID="smdsMenu" runat="server" ShowStartingNode="false" />
<div class="cols">
    <div class="card">
        <h2><i class="fa-solid fa-bars"></i> Horizontal menu</h2>
        <asp:Menu ID="mnuActions" runat="server" Orientation="Horizontal" CssClass="menu" OnMenuItemClick="mnuActions_MenuItemClick" StaticEnableDefaultPopOutImage="false">
            <Items>
                <asp:MenuItem Text="File" Value="file"><asp:MenuItem Text="New" Value="new" ToolTip="Create" /><asp:MenuItem Text="Open" Value="open"><asp:MenuItem Text="Recent" Value="recent" /></asp:MenuItem></asp:MenuItem>
                <asp:MenuItem Text="Home" NavigateUrl="~/Default.aspx" />
                <asp:MenuItem Text="Help" Value="help" Selected="true" />
                <asp:MenuItem Text="Off" Value="off" Enabled="false" />
            </Items>
            <StaticMenuItemStyle HorizontalPadding="8px" /><StaticSelectedStyle Font-Bold="true" /><DynamicMenuStyle BorderWidth="1px" BorderStyle="Solid" BorderColor="#DDE3E8" />
        </asp:Menu>
        <asp:Label ID="lblMenu" runat="server" CssClass="result" Text="No menu item clicked." />
    </div>
    <div class="card">
        <h2><i class="fa-solid fa-sitemap"></i> Site map menu</h2>
        <asp:Menu ID="mnuSite" runat="server" DataSourceID="smdsMenu" CssClass="menu" StaticDisplayLevels="1" MaximumDynamicDisplayLevels="1" />
    </div>
    <div class="card">
        <h2><i class="fa-solid fa-table"></i> Table rendering</h2>
        <asp:Menu ID="mnuTable" runat="server" RenderingMode="Table"><Items><asp:MenuItem Text="Alpha" /><asp:MenuItem Text="Beta"><asp:MenuItem Text="Gamma" /></asp:MenuItem></Items></asp:Menu>
    </div>
    <div class="card">
        <h2><i class="fa-solid fa-route"></i> SiteMapPath</h2>
        <p><asp:SiteMapPath ID="smpDefault" runat="server" /></p>
        <p><asp:SiteMapPath ID="smpStyled" runat="server" PathDirection="CurrentToRoot" RenderCurrentNodeAsLink="true" ParentLevelsDisplayed="1" ShowToolTips="false">
            <PathSeparatorTemplate> <i class="fa-solid fa-angle-left"></i> </PathSeparatorTemplate>
            <CurrentNodeTemplate><strong><%# Eval("Title") %></strong></CurrentNodeTemplate>
        </asp:SiteMapPath></p>
    </div>
</div>
</asp:Content>
