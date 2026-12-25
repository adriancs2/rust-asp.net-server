<%@ Control Language="C#" AutoEventWireup="true" CodeBehind="Counter.ascx.cs" Inherits="ClassASPNET.CounterControl" %>
<div class="box">
    <strong><asp:Literal ID="litCaption" runat="server" /></strong>
    <asp:Label ID="lblValue" runat="server" CssClass="tag" />
    <asp:Button ID="btnUp" runat="server" Text="Add one" OnClick="btnUp_Click" CssClass="btn-plain" />
</div>
