<%@ Page Title="Web Parts" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="Parts.aspx.cs" Inherits="ClassASPNET.PartsPage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<asp:WebPartManager ID="wpmMain" runat="server" />
<div class="cols">
    <asp:WebPartZone ID="wpzLeft" runat="server" HeaderText="Left zone" CssClass="zone">
        <ZoneTemplate>
            <asp:Label ID="lblNews" runat="server" title="News" Text="Release 4.8 is available." />
            <asp:Calendar ID="calPart" runat="server" title="Schedule" VisibleDate="2025-05-01" />
        </ZoneTemplate>
    </asp:WebPartZone>
    <asp:WebPartZone ID="wpzRight" runat="server" HeaderText="Right zone" CssClass="zone" LayoutOrientation="Vertical">
        <ZoneTemplate>
            <asp:BulletedList ID="blLinks" runat="server" title="Links"><asp:ListItem>First</asp:ListItem><asp:ListItem>Second</asp:ListItem></asp:BulletedList>
        </ZoneTemplate>
    </asp:WebPartZone>
</div>
<div class="card"><asp:Label ID="lblParts" runat="server" CssClass="result" /></div>
</asp:Content>
