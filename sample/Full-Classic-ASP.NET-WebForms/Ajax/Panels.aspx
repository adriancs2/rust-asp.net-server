<%@ Page Title="UpdatePanel" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="Panels.aspx.cs" Inherits="ClassASPNET.PanelsPage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<asp:ScriptManager ID="smMain" runat="server" EnablePartialRendering="true" AsyncPostBackTimeout="30"><Scripts><asp:ScriptReference Path="~/Content/js/panels.js" /></Scripts></asp:ScriptManager>
<div class="cols">
    <div class="card">
        <h2><i class="fa-solid fa-arrows-rotate"></i> Triggers</h2>
        <asp:UpdatePanel ID="upMain" runat="server" UpdateMode="Conditional">
            <ContentTemplate>
                <p>Inside: <asp:Label ID="lblInside" runat="server" Text="0" /></p>
                <asp:Button ID="btnInside" runat="server" Text="Update inside" OnClick="btnInside_Click" />
            </ContentTemplate>
            <Triggers><asp:AsyncPostBackTrigger ControlID="btnOutside" EventName="Click" /><asp:PostBackTrigger ControlID="btnFull" /></Triggers>
        </asp:UpdatePanel>
        <asp:Button ID="btnOutside" runat="server" Text="Trigger from outside" OnClick="btnInside_Click" CssClass="btn-plain" />
        <asp:Button ID="btnFull" runat="server" Text="Full postback" OnClick="btnFull_Click" CssClass="btn-plain" />
        <p>Outside: <asp:Label ID="lblOutside" runat="server" Text="0" /></p>
        <asp:UpdateProgress ID="uprMain" runat="server" AssociatedUpdatePanelID="upMain" DisplayAfter="200"><ProgressTemplate><span class="progress"><i class="fa-solid fa-spinner fa-spin"></i> Working</span></ProgressTemplate></asp:UpdateProgress>
    </div>
    <div class="card">
        <h2><i class="fa-regular fa-clock"></i> Timer and nested panel</h2>
        <asp:UpdatePanel ID="upTimer" runat="server" RenderMode="Inline" ChildrenAsTriggers="false" UpdateMode="Conditional">
            <ContentTemplate>
                <asp:Timer ID="tmrTick" runat="server" Interval="60000" OnTick="tmrTick_Tick" />
                <asp:Label ID="lblTick" runat="server" Text="No tick yet." />
            </ContentTemplate>
        </asp:UpdatePanel>
    </div>
</div>
<asp:PlaceHolder ID="phProxy" runat="server"><asp:ScriptManagerProxy ID="smpProxy" runat="server" /></asp:PlaceHolder>
</asp:Content>
