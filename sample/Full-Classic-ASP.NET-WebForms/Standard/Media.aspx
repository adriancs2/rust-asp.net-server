<%@ Page Title="Images and content" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="Media.aspx.cs" Inherits="ClassASPNET.MediaPage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<div class="cols">
    <div class="card">
        <h2><i class="fa-regular fa-image"></i> Image</h2>
        <asp:Image ID="imgLogo" runat="server" ImageUrl="~/Content/img/logo.svg" AlternateText="Classic Admin logo" ImageAlign="Middle" BorderWidth="0" />
        <asp:Image ID="imgEmpty" runat="server" ImageUrl="~/Content/img/save.svg" GenerateEmptyAlternateText="true" DescriptionUrl="~/Default.aspx" />
    </div>
    <div class="card">
        <h2><i class="fa-regular fa-map"></i> ImageMap</h2>
        <asp:ImageMap ID="mapRegions" runat="server" ImageUrl="~/Content/img/regions.svg" AlternateText="Regions" HotSpotMode="PostBack" OnClick="mapRegions_Click">
            <asp:RectangleHotSpot Left="0" Top="0" Right="100" Bottom="100" PostBackValue="West" AlternateText="West" />
            <asp:CircleHotSpot X="150" Y="50" Radius="50" PostBackValue="Centre" AlternateText="Centre" />
            <asp:PolygonHotSpot Coordinates="200,100,250,0,300,100" HotSpotMode="Navigate" NavigateUrl="~/Default.aspx" AlternateText="East" />
        </asp:ImageMap>
        <asp:Label ID="lblRegion" runat="server" CssClass="result" Text="Pick a region." />
    </div>
    <div class="card">
        <h2><i class="fa-solid fa-rectangle-ad"></i> AdRotator</h2>
        <asp:AdRotator ID="adHouse" runat="server" AdvertisementFile="~/App_Data/ads.xml" KeywordFilter="house" Target="_self" OnAdCreated="adHouse_AdCreated" />
    </div>
    <div class="card">
        <h2><i class="fa-solid fa-file-code"></i> Xml</h2>
        <asp:Xml ID="xmlCatalog" runat="server" DocumentSource="~/App_Data/catalog.xml" TransformSource="~/App_Data/catalog.xslt" />
    </div>
    <div class="card">
        <h2><i class="fa-solid fa-shuffle"></i> Substitution</h2>
        <p>Written after caching: <asp:Substitution ID="subUser" runat="server" MethodName="CurrentMethod" /></p>
    </div>
</div>
</asp:Content>
