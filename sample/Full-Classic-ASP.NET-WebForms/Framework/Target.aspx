<%@ Page Title="Target page" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="Target.aspx.cs" Inherits="ClassASPNET.TargetPage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<div class="card"><asp:Label ID="lblSource" runat="server" CssClass="result" /></div>
<p><asp:HyperLink ID="lnkBack" runat="server" NavigateUrl="~/Framework/Lifecycle.aspx" Text="Back to the page lifecycle" /></p>
</asp:Content>
