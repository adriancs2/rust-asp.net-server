<%@ Page Title="Page lifecycle" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="Lifecycle.aspx.cs" Inherits="ClassASPNET.LifecyclePage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<div class="card">
    <div class="row">
        <asp:TextBox ID="txtValue" runat="server" Text="start" OnInit="txtValue_Init" OnLoad="txtValue_Load" OnPreRender="txtValue_PreRender" OnTextChanged="txtValue_TextChanged" />
        <asp:Button ID="btnGo" runat="server" Text="Post back" OnClick="btnGo_Click" />
        <asp:Button ID="btnCross" runat="server" Text="Post to another page" PostBackUrl="~/Framework/Target.aspx" CssClass="btn-plain" />
        <asp:Button ID="btnTransfer" runat="server" Text="Server.Transfer" OnClick="btnTransfer_Click" CssClass="btn-plain" />
        <asp:Button ID="btnRedirect" runat="server" Text="Redirect" OnClick="btnRedirect_Click" CssClass="btn-plain" />
        <asp:Button ID="btnFail" runat="server" Text="Throw an error" OnClick="btnFail_Click" CssClass="btn-danger" />
    </div>
</div>
</asp:Content>
