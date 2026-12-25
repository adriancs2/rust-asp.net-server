<%@ Page Title="Buttons and links" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="Buttons.aspx.cs" Inherits="ClassASPNET.ButtonsPage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<div class="cols">
    <div class="card">
        <h2><i class="fa-solid fa-hand-pointer"></i> Button</h2>
        <div class="row">
            <asp:Button ID="btnSave" runat="server" Text="Save" OnClick="btnSave_Click" ToolTip="Save the record" AccessKey="S" />
            <asp:Button ID="btnApprove" runat="server" Text="Approve" CommandName="Approve" CommandArgument="42" OnCommand="Any_Command" CssClass="btn-plain" />
            <asp:Button ID="btnConfirm" runat="server" Text="Delete" CssClass="btn-danger" OnClientClick="return confirm('Delete this record?');" OnClick="btnConfirm_Click" />
            <asp:Button ID="btnOff" runat="server" Text="Disabled" Enabled="false" />
            <asp:Button ID="btnScript" runat="server" Text="Script submit" UseSubmitBehavior="false" OnClick="btnSave_Click" CssClass="btn-plain" />
        </div>
    </div>
    <div class="card">
        <h2><i class="fa-solid fa-link"></i> LinkButton</h2>
        <div class="row">
            <asp:LinkButton ID="lnkRefresh" runat="server" OnClick="lnkRefresh_Click" CssClass="btn"><i class="fa-solid fa-rotate"></i> Refresh</asp:LinkButton>
            <asp:LinkButton ID="lnkArchive" runat="server" Text="Archive" CommandName="Archive" CommandArgument="7" OnCommand="Any_Command" />
            <asp:LinkButton ID="lnkOff" runat="server" Text="Disabled link" Enabled="false" />
        </div>
    </div>
    <div class="card">
        <h2><i class="fa-solid fa-image"></i> ImageButton</h2>
        <asp:ImageButton ID="imgSave" runat="server" ImageUrl="~/Content/img/save.svg" AlternateText="Save" Width="32px" Height="32px" OnClick="imgSave_Click" />
    </div>
    <div class="card">
        <h2><i class="fa-solid fa-arrow-up-right-from-square"></i> HyperLink</h2>
        <div class="row">
            <asp:HyperLink ID="lnkHome" runat="server" NavigateUrl="~/Default.aspx" Text="Dashboard" ToolTip="Go to the dashboard" />
            <asp:HyperLink ID="lnkNew" runat="server" NavigateUrl="https://example.com/?a=1&b=2" Target="_blank">External site</asp:HyperLink>
            <asp:HyperLink ID="lnkImage" runat="server" NavigateUrl="~/Default.aspx" ImageUrl="~/Content/img/logo.svg" Text="Logo" />
            <asp:HyperLink ID="lnkDisabled" runat="server" NavigateUrl="~/Default.aspx" Text="Disabled" Enabled="false" />
        </div>
    </div>
</div>
<div class="card">
    <h2>Result</h2>
    <asp:Label ID="lblResult" runat="server" CssClass="result" Text="Nothing clicked yet." />
    <p>Clicks so far: <asp:Label ID="lblCount" runat="server" Text="0" Font-Bold="true" ForeColor="#0B6E6E" /></p>
</div>
</asp:Content>
