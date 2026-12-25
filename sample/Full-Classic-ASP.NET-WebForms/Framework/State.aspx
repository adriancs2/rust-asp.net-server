<%@ Page Title="State" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="State.aspx.cs" Inherits="ClassASPNET.StatePage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<div class="card">
    <asp:Table ID="tblState" runat="server" CssClass="table" EnableViewState="false" />
    <div class="row">
        <asp:Button ID="btnPost" runat="server" Text="Post back" OnClick="btnPost_Click" />
        <asp:Button ID="btnClear" runat="server" Text="Clear session" OnClick="btnClear_Click" CssClass="btn-plain" />
        <asp:HyperLink ID="lnkQuery" runat="server" NavigateUrl="~/Framework/State.aspx?name=Ann%20Lee&tag=a&tag=b" Text="Open with a query string" />
    </div>
</div>
</asp:Content>
