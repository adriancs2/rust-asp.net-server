<%@ Page Title="Login status" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="Status.aspx.cs" Inherits="ClassASPNET.StatusPage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<div class="card">
    <asp:LoginView ID="lvStatus" runat="server" OnViewChanged="lvStatus_ViewChanged">
        <AnonymousTemplate><p>You are not signed in.</p></AnonymousTemplate>
        <LoggedInTemplate><p>You are signed in as <asp:LoginName ID="lnName" runat="server" FormatString="user {0}" />.</p></LoggedInTemplate>
        <RoleGroups><asp:RoleGroup Roles="Administrators"><ContentTemplate><p>Administrator tools for <asp:LoginName ID="lnAdmin" runat="server" Font-Bold="true" />.</p></ContentTemplate></asp:RoleGroup></RoleGroups>
    </asp:LoginView>
    <asp:LoginStatus ID="lsStatus" runat="server" LogoutAction="Refresh" OnLoggingOut="lsStatus_LoggingOut" OnLoggedOut="lsStatus_LoggedOut" />
</div>
<div class="card">
    <h2>Identity</h2>
    <asp:Label ID="lblIdentity" runat="server" CssClass="result" />
</div>
</asp:Content>
