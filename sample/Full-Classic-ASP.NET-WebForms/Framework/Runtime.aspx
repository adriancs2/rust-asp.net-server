<%@ Page Title="Runtime services" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="Runtime.aspx.cs" Inherits="ClassASPNET.RuntimePage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<div class="card"><asp:GridView ID="gvFacts" runat="server" CssClass="table" GridLines="None" AutoGenerateColumns="false"><Columns><asp:BoundField DataField="Key" HeaderText="Call" /><asp:BoundField DataField="Value" HeaderText="Result" /></Columns></asp:GridView></div>
</asp:Content>
